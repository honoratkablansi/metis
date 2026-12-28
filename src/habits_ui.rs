//! Habits UI (`docs/HABITS.md` §5): the week grid, the add/edit dialog, the
//! habits strip in project views and the row menus.

use chrono::{Datelike as _, Days, NaiveDate};
use gpui::{
    AnyElement, Context, Entity, FontWeight, Hsla, SharedString, Subscription, Window, div,
    prelude::*, px,
};
use gpui_component::input::{Input, InputEvent, InputState};

use crate::habit::{Habit, HabitDraft, week_days, week_start};
use crate::settings::{Settings, StartOfWeek};
use crate::store::{Id, today};
use crate::theme::{filter_color, item_color};
use crate::ui::{self, MenuItem, icon, theme};
use crate::workspace::{Modal, View, Workspace, click_point};

/// Width of one day cell in the grid.
const CELL: f32 = 34.;

pub struct HabitsUi {
    /// Weeks from the current one (0 = this week, -1 = last week).
    pub week_offset: i64,
    pub show_archived: bool,
    /// The add/edit dialog's choices (name and emoji live in the inputs).
    pub draft: HabitDraft,
    pub name_input: Entity<InputState>,
    pub emoji_input: Entity<InputState>,
    /// Keyboard cursor in the grid: (habit, day index 0..7).
    pub cursor: Option<(Id, usize)>,
    /// The week an automatic seal was last tried for, this run.
    pub auto_sealed: Option<NaiveDate>,
    // Stakes (`habit_stake_ui.rs`).
    pub stake_amount_input: Entity<InputState>,
    pub stake_referee_input: Entity<InputState>,
    pub stake_forfeit_input: Entity<InputState>,
    pub stake_contract_input: Entity<InputState>,
    pub stake_weeks: u8,
    pub stake_lock: bool,
    #[cfg(feature = "native")]
    pub stake_view: Option<crate::native::stake::StakeContractView>,
    pub stake_error: Option<String>,
    pub stake_busy: Option<&'static str>,
    _subscriptions: Vec<Subscription>,
}

impl HabitsUi {
    pub fn new(window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let name_input = cx.new(|cx| InputState::new(window, cx).placeholder("Habit name"));
        let emoji_input = cx.new(|cx| InputState::new(window, cx).placeholder("🙂"));
        let input = |p: &str, window: &mut Window, cx: &mut Context<Workspace>| {
            let p = p.to_string();
            cx.new(|cx| InputState::new(window, cx).placeholder(p))
        };
        let stake_amount_input = input("5", window, cx);
        let stake_referee_input = input("Referee id", window, cx);
        let stake_forfeit_input = input("mn_addr_…", window, cx);
        let stake_contract_input = input("Stake contract address (hex)", window, cx);
        let mut subs = Vec::new();
        for input in [&name_input, &emoji_input] {
            subs.push(cx.subscribe_in(
                input,
                window,
                |this, _, ev: &InputEvent, window, cx| match ev {
                    InputEvent::PressEnter { .. } => this.submit_habit(window, cx),
                    InputEvent::Change => cx.notify(),
                    _ => {}
                },
            ));
        }
        Self {
            week_offset: 0,
            show_archived: false,
            draft: HabitDraft::default(),
            name_input,
            emoji_input,
            cursor: None,
            auto_sealed: None,
            stake_amount_input,
            stake_referee_input,
            stake_forfeit_input,
            stake_contract_input,
            stake_weeks: 4,
            stake_lock: false,
            #[cfg(feature = "native")]
            stake_view: None,
            stake_error: None,
            stake_busy: None,
            _subscriptions: subs,
        }
    }
}

/// "Nov 16 – 22", "Nov 30 – Dec 6", with the year when it isn't this year.
pub fn week_label(start: NaiveDate, today: NaiveDate) -> String {
    let end = start + Days::new(6);
    let year = if end.year() != today.year() || start.year() != today.year() {
        format!(", {}", end.year())
    } else {
        String::new()
    };
    if start.month() == end.month() {
        format!("{} – {}{year}", start.format("%b %-d"), end.format("%-d"))
    } else {
        format!("{} – {}{year}", start.format("%b %-d"), end.format("%b %-d"))
    }
}

/// "4 wk", "1 wk", "–".
pub fn streak_label(n: usize) -> String {
    if n == 0 { "–".into() } else { format!("{n} wk") }
}

impl Workspace {
    fn habit_sow(&self, cx: &Context<Self>) -> StartOfWeek {
        cx.global::<Settings>().start_week
    }

    /// First day of the week shown in the Habits view.
    pub fn habits_shown_week(&self, cx: &Context<Self>) -> NaiveDate {
        let current = week_start(today(), self.habit_sow(cx));
        if self.habits.week_offset >= 0 {
            current + Days::new(7 * self.habits.week_offset as u64)
        } else {
            current - Days::new(7 * self.habits.week_offset.unsigned_abs())
        }
    }

    pub fn habits_change_week(&mut self, delta: i64, cx: &mut Context<Self>) {
        // Never past the current week: there is nothing to tick there.
        self.habits.week_offset = (self.habits.week_offset + delta).min(0);
        cx.notify();
    }

    pub fn habits_this_week(&mut self, cx: &mut Context<Self>) {
        self.habits.week_offset = 0;
        cx.notify();
    }

    fn habit_color(&self, h: &Habit, cx: &Context<Self>) -> Hsla {
        if h.color.is_empty() {
            theme(cx).accent
        } else {
            item_color(&h.color)
        }
    }

    pub fn toggle_habit(&mut self, id: Id, day: NaiveDate, cx: &mut Context<Self>) {
        if let Err(err) = self.store.toggle_habit_day(id, day, today()) {
            self.show_error(err, cx);
        }
        cx.notify();
    }

    /// Habits shown in the Habits view, grouped: global first, then by
    /// project in sidebar order.
    fn habit_groups(&self) -> Vec<(Option<Id>, Vec<Habit>)> {
        let shown: Vec<Habit> = if self.habits.show_archived {
            self.store.habits.clone()
        } else {
            self.store.active_habits().cloned().collect()
        };
        let mut groups: Vec<(Option<Id>, Vec<Habit>)> = Vec::new();
        let global: Vec<Habit> = shown.iter().filter(|h| h.project_id.is_none()).cloned().collect();
        if !global.is_empty() {
            groups.push((None, global));
        }
        let mut order: Vec<Id> = self.store.sidebar_projects().iter().map(|p| p.id).collect();
        // Archived projects (only with "Show Archived") go last.
        for p in &self.store.projects {
            if !order.contains(&p.id) {
                order.push(p.id);
            }
        }
        for p in order {
            let hs: Vec<Habit> =
                shown.iter().filter(|h| h.project_id == Some(p)).cloned().collect();
            if !hs.is_empty() {
                groups.push((Some(p), hs));
            }
        }
        groups
    }

    // ----- the Habits view -------------------------------------------------

    pub fn render_habits_body(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = theme(cx).clone();
        let today = today();
        let sow = self.habit_sow(cx);
        let start = self.habits_shown_week(cx);
        let days = week_days(start);
        let groups = self.habit_groups();
        if groups.is_empty() {
            return vec![self.render_habits_empty(cx)];
        }
        let seal = self.store.habit_seal(start).map(|(s, _)| s);
        let mut out = vec![self.render_habits_week_bar(start, today, cx)];
        // Weekday names over the cells.
        out.push(
            div()
                .flex()
                .items_center()
                .h(px(24.))
                .pl(px(8.))
                .text_xs()
                .text_color(t.text_muted)
                .child(div().flex_1())
                .children(days.iter().map(|d| {
                    div()
                        .w(px(CELL))
                        .flex()
                        .justify_center()
                        .when(*d == today, |e| e.text_color(t.accent).font_weight(FontWeight::BOLD))
                        .child(d.format("%a").to_string())
                }))
                .child(div().w(px(64.)).flex().justify_end().child("week"))
                .child(div().w(px(62.)).flex().justify_end().child("6 wk"))
                .child(div().w(px(64.)).flex().justify_end().child("streak"))
                .child(div().w(px(32.)))
                .into_any_element(),
        );
        for (project, habits) in groups {
            out.push(self.render_habit_group_header(project, cx));
            for h in habits {
                let changed = seal
                    .as_ref()
                    .and_then(|s| self.store.habit_changed_after_seal(s, h.id))
                    .unwrap_or(false);
                out.push(self.render_habit_row(&h, days, today, sow, changed, cx));
            }
        }
        let (met, total) = self.store.habits_on_track(start);
        out.push(
            div()
                .pt(px(14.))
                .pl(px(8.))
                .text_xs()
                .text_color(t.text_muted)
                .child(if start == week_start(today, sow) {
                    format!("{met} of {total} on track this week")
                } else {
                    format!("{met} of {total} met that week")
                })
                .into_any_element(),
        );
        // Flowline-inspired 8-week dot-matrix consistency heatmap.
        out.push(self.render_habits_dot_heatmap(start, today, cx));
        out
    }

    /// Compact multi-week dot-matrix heatmap showing 8 weeks of habit cadence
    /// (`Flowline` + `HABITS.md` §10).
    fn render_habits_dot_heatmap(
        &self,
        shown_week: NaiveDate,
        today: NaiveDate,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = theme(cx).clone();
        let active: Vec<Habit> = self.store.active_habits().cloned().collect();
        let total_habits = active.len().max(1);
        let weeks: Vec<NaiveDate> = (0..8)
            .rev()
            .map(|w| shown_week - Days::new(w * 7))
            .collect();
        let mut total_ticks = 0usize;
        for w in &weeks {
            for day in week_days(*w) {
                for h in &active {
                    if self.store.habit_checked(h.id, day) {
                        total_ticks += 1;
                    }
                }
            }
        }
        div()
            .mt(px(16.))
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
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .p(px(12.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(icon("history", px(13.), t.accent))
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .child("8-week consistency heatmap"),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(t.text_muted)
                                    .child(format!("{total_ticks} check-ins across 8 weeks")),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .justify_between()
                            .gap(px(10.))
                            .children(weeks.into_iter().enumerate().map(|(wix, ws)| {
                                let days = week_days(ws);
                                let is_shown = ws == shown_week;
                                div()
                                    .id(("habit-hm-week", wix))
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap(px(5.))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .children(days.iter().enumerate().map(|(dix, &day)| {
                                                let count = active
                                                    .iter()
                                                    .filter(|h| self.store.habit_checked(h.id, day))
                                                    .count();
                                                let future = day > today;
                                                let is_today = day == today;
                                                let ratio = count as f32 / total_habits as f32;
                                                let dot_bg = if future {
                                                    t.border_variant.opacity(0.35)
                                                } else if count == 0 {
                                                    t.border_variant
                                                } else if is_today {
                                                    t.accent
                                                } else {
                                                    t.accent.opacity(0.35 + 0.65 * ratio)
                                                };
                                                let tip = format!(
                                                    "{} · {count}/{total_habits} habits",
                                                    day.format("%a %b %-d")
                                                );
                                                div()
                                                    .id(("hm-dot", wix * 7 + dix))
                                                    .size(px(8.))
                                                    .rounded_full()
                                                    .bg(dot_bg)
                                                    .when(is_today, |d| {
                                                        d.border_1().border_color(t.text)
                                                    })
                                                    .tooltip(move |w, cx| {
                                                        crate::sidebar::tooltip(&tip, w, cx)
                                                    })
                                            })),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(if is_shown {
                                                t.accent
                                            } else {
                                                t.text_muted
                                            })
                                            .when(is_shown, |d| d.font_weight(FontWeight::BOLD))
                                            .child(ws.format("%b %-d").to_string()),
                                    )
                            })),
                    ),
            )
            .into_any_element()
    }

    fn render_habits_week_bar(
        &self,
        start: NaiveDate,
        today: NaiveDate,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = theme(cx).clone();
        let current = self.habits.week_offset == 0;
        div()
            .flex()
            .items_center()
            .gap(px(4.))
            .pb(px(10.))
            .child(
                ui::icon_button("habits-prev", "chevron-left", cx)
                    .tooltip(|w, cx| crate::sidebar::tooltip("Previous Week  [", w, cx))
                    .on_click(cx.listener(|this, _, _, cx| this.habits_change_week(-1, cx))),
            )
            .child(
                div()
                    .min_w(px(132.))
                    .flex()
                    .justify_center()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .child(week_label(start, today)),
            )
            .children(self.render_seal_badge(start, cx))
            .child(
                ui::icon_button("habits-next", "chevron-right", cx)
                    .when(current, |b| b.opacity(0.35))
                    .tooltip(|w, cx| crate::sidebar::tooltip("Next Week  ]", w, cx))
                    .on_click(cx.listener(|this, _, _, cx| this.habits_change_week(1, cx))),
            )
            .when(!current, |d| {
                d.child(
                    div()
                        .id("habits-today")
                        .ml(px(6.))
                        .px(px(10.))
                        .py(px(3.))
                        .rounded(px(6.))
                        .text_xs()
                        .cursor_pointer()
                        .bg(t.element_hover)
                        .hover(|s| s.bg(t.element_active))
                        .child("This Week")
                        .on_click(cx.listener(|this, _, _, cx| this.habits_this_week(cx))),
                )
            })
            .child(div().flex_1())
            .child(
                div()
                    .id("habits-add")
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .px(px(10.))
                    .py(px(4.))
                    .rounded(px(6.))
                    .text_xs()
                    .cursor_pointer()
                    .text_color(t.text_muted)
                    .hover(|s| s.bg(t.element_hover).text_color(t.text))
                    .child(icon("plus", px(13.), t.text_muted))
                    .child("Add Habit")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_habit_dialog(None, None, window, cx)
                    })),
            )
            .into_any_element()
    }

    fn render_habit_group_header(&self, project: Option<Id>, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let (name, color) = match project.and_then(|p| self.store.project(p)) {
            Some(p) if p.is_inbox => ("Inbox".to_string(), filter_color("inbox")),
            Some(p) => (p.name.clone(), item_color(&p.color)),
            None => ("No Project".to_string(), t.text_muted),
        };
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .pt(px(14.))
            .pb(px(4.))
            .pl(px(8.))
            .border_b_1()
            .border_color(t.border_variant)
            .child(div().size(px(8.)).rounded_full().bg(color))
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::BOLD)
                    .child(name),
            )
            .into_any_element()
    }

    fn render_habit_row(
        &self,
        h: &Habit,
        days: [NaiveDate; 7],
        today: NaiveDate,
        sow: StartOfWeek,
        changed_after_seal: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = theme(cx).clone();
        let color = self.habit_color(h, cx);
        let id = h.id;
        let count = self.store.habit_week_count(id, days[0]);
        let target = h.weekly_target as usize;
        let met = count >= target;
        let streak = self.store.habit_streak(id, today, sow);
        let best = self.store.habit_best_streak(id, sow);
        let cursor = self.habits.cursor;
        let cells = days.iter().enumerate().map(|(ix, &day)| {
            let checked = self.store.habit_checked(id, day);
            let future = day > today;
            let is_today = day == today;
            let focused = cursor == Some((id, ix));
            div()
                .id(SharedString::from(format!("habit-cell-{id}-{ix}")))
                .w(px(CELL))
                .h(px(32.))
                .flex()
                .items_center()
                .justify_center()
                .when(!future, |d| d.cursor_pointer())
                .child(
                    div()
                        .size(px(22.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .border_2()
                        .border_color(if checked {
                            color
                        } else if is_today {
                            t.accent
                        } else {
                            t.border
                        })
                        .when(checked, |d| d.bg(color))
                        .when(future, |d| d.opacity(0.3))
                        .when(focused, |d| d.shadow_md().border_color(t.text))
                        .when(checked, |d| d.child(icon("check", px(13.), t.background))),
                )
                .when(!future, |d| {
                    d.hover(|s| s.bg(t.element_hover).rounded(px(6.)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.habits.cursor = Some((id, ix));
                            this.toggle_habit(id, day, cx)
                        }))
                })
                .into_any_element()
        });
        let mut subtitle = if h.is_archived {
            "Archived".to_string()
        } else if target == 7 {
            "Every day".to_string()
        } else {
            format!("{target}× a week")
        };
        if changed_after_seal {
            subtitle.push_str(" · changed after seal");
        }
        if let Some(b) = self.habit_stake_badge(id, cx) {
            subtitle.push_str(" · ");
            subtitle.push_str(&b);
        }
        if let Some(s) = self.habit_shared(id, days[0]) {
            subtitle.push_str(&match (s.vouched, s.doubted) {
                (0, 0) => " · shared".to_string(),
                (v, 0) => format!(" · shared, {v} vouched"),
                (v, x) => format!(" · shared, {v} vouched, {x} doubted"),
            });
        }
        let project_archived = h
            .project_id
            .and_then(|p| self.store.project(p))
            .is_some_and(|p| p.is_archived);
        div()
            .id(SharedString::from(format!("habit-row-{id}")))
            .group("habit-row")
            .flex()
            .items_center()
            .h(px(40.))
            .pl(px(8.))
            .rounded(px(6.))
            .hover(|s| s.bg(t.element_hover.opacity(0.5)))
            .when(h.is_archived || project_archived, |d| d.opacity(0.55))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(if h.emoji.is_empty() {
                        div()
                            .size(px(20.))
                            .rounded(px(5.))
                            .bg(color.opacity(0.18))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon("target", px(13.), color))
                            .into_any_element()
                    } else {
                        div().w(px(20.)).child(h.emoji.clone()).into_any_element()
                    })
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w_0()
                            .child(div().text_sm().truncate().child(h.name.clone()))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(t.text_muted)
                                    .child(subtitle),
                            ),
                    ),
            )
            .children(cells)
            .child(
                div()
                    .id(SharedString::from(format!("habit-week-{id}")))
                    .w(px(64.))
                    .flex()
                    .justify_end()
                    .items_center()
                    .gap(px(4.))
                    .text_sm()
                    .text_color(if met { color } else { t.text })
                    .when(met, |d| d.font_weight(FontWeight::BOLD))
                    .child(format!("{}/{target}", count.min(target)))
                    .when(met, |d| d.child(icon("circle-check", px(13.), color)))
                    .when(count > target, |d| {
                        let tip = format!("{count} days this week");
                        d.tooltip(move |w, cx| crate::sidebar::tooltip(&tip, w, cx))
                    }),
            )
            // Compact 6-week dot-matrix trail per habit (`Flowline`).
            .child(
                div()
                    .w(px(62.))
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(3.))
                    .children((0..6u64).rev().map(|w| {
                        let ws = days[0] - Days::new(w * 7);
                        let c = self.store.habit_week_count(id, ws);
                        let hit = c >= target;
                        let bg = if hit {
                            color
                        } else if c > 0 {
                            color.opacity(0.42)
                        } else {
                            t.border_variant
                        };
                        div().size(px(6.)).rounded_full().bg(bg)
                    })),
            )
            .child(
                div()
                    .id(SharedString::from(format!("habit-streak-{id}")))
                    .w(px(64.))
                    .flex()
                    .justify_end()
                    .items_center()
                    .gap(px(4.))
                    .text_sm()
                    .text_color(if streak > 0 { t.text } else { t.text_muted })
                    .when(streak > 0, |d| d.child(icon("flame", px(13.), color)))
                    .child(streak_label(streak))
                    .tooltip(move |w, cx| {
                        crate::sidebar::tooltip(&format!("Best streak: {}", streak_label(best)), w, cx)
                    }),
            )
            .child(
                div().w(px(32.)).flex().justify_center().child(
                    ui::icon_button(
                        SharedString::from(format!("habit-more-{id}")),
                        "ellipsis-vertical",
                        cx,
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let items = this.habit_menu(id, cx);
                        this.open_menu(click_point(window), items, cx);
                    })),
                ),
            )
            .into_any_element()
    }

    fn render_habits_empty(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(10.))
            .pt(px(110.))
            .child(icon("target", px(96.), t.text_muted.opacity(0.6)))
            .child(
                div()
                    .pt(px(12.))
                    .text_lg()
                    .font_weight(FontWeight::BOLD)
                    .child("Build a Habit"),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(t.text_muted)
                    .child("Pick something to do a few days a week, then tick the days you do it"),
            )
            .child(
                div()
                    .id("habits-empty-add")
                    .mt(px(8.))
                    .px(px(14.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .bg(t.accent)
                    .text_color(t.on_accent)
                    .text_sm()
                    .child("Add Habit")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_habit_dialog(None, None, window, cx)
                    })),
            )
            .into_any_element()
    }

    /// The row ⋮ menu.
    pub fn habit_menu(&self, id: Id, cx: &Context<Self>) -> Vec<MenuItem> {
        let Some(h) = self.store.habit(id) else {
            return vec![];
        };
        let archived = h.is_archived;
        let mut items = vec![
            MenuItem::entry("Edit…", move |this, window, cx| {
                this.open_habit_dialog(Some(id), None, window, cx)
            })
            .icon("pencil", None),
            MenuItem::entry("Move Up", move |this, _, cx| this.habit_move(id, -1, cx))
                .icon("arrow-up", None),
            MenuItem::entry("Move Down", move |this, _, cx| this.habit_move(id, 1, cx))
                .icon("arrow-down", None),
            MenuItem::Separator,
            MenuItem::Header("Move to Project".into()),
            MenuItem::entry("No Project", move |this, _, cx| {
                this.habit_set_project(id, None, cx)
            })
            .checked(h.project_id.is_none()),
        ];
        for p in self.store.sidebar_projects() {
            let pid = p.id;
            items.push(
                MenuItem::entry(
                    if p.is_inbox { "Inbox".to_string() } else { p.name.clone() },
                    move |this, _, cx| this.habit_set_project(id, Some(pid), cx),
                )
                .checked(h.project_id == Some(pid)),
            );
        }
        items.extend(self.habit_team_menu(id, self.habits_shown_week(cx)));
        items.extend(self.habit_midnight_menu(id, cx));
        items.extend(self.habit_stake_menu(id, cx));
        items.push(MenuItem::Separator);
        items.push(
            MenuItem::entry(if archived { "Unarchive" } else { "Archive" }, move |this, _, cx| {
                if let Err(err) = this.store.set_habit_archived(id, !archived) {
                    this.show_error(err, cx);
                }
                cx.notify();
            })
            .icon("archive", None),
        );
        items.push(
            MenuItem::entry("Delete…", move |this, window, cx| {
                this.open_modal(Modal::DeleteHabit(id), window, cx)
            })
            .icon("trash-2", None)
            .danger(),
        );
        items
    }

    fn habit_move(&mut self, id: Id, delta: i64, cx: &mut Context<Self>) {
        let order: Vec<Id> = self.store.habits.iter().map(|h| h.id).collect();
        let Some(pos) = order.iter().position(|&h| h == id) else {
            return;
        };
        let before = if delta < 0 {
            if pos == 0 {
                return;
            }
            Some(order[pos - 1])
        } else {
            if pos + 1 >= order.len() {
                return;
            }
            order.get(pos + 2).copied()
        };
        if let Err(err) = self.store.move_habit(id, before) {
            self.show_error(err, cx);
        }
        cx.notify();
    }

    fn habit_set_project(&mut self, id: Id, project: Option<Id>, cx: &mut Context<Self>) {
        if let Err(err) = self.store.set_habit_project(id, project) {
            self.show_error(err, cx);
        }
        cx.notify();
    }

    // ----- add / edit dialog -------------------------------------------------

    /// Open the dialog for a new habit (`id` None, optionally in `project`)
    /// or to edit one.
    pub fn open_habit_dialog(
        &mut self,
        id: Option<Id>,
        project: Option<Id>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let draft = match id.and_then(|id| self.store.habit(id)) {
            Some(h) => HabitDraft {
                name: h.name.clone(),
                emoji: h.emoji.clone(),
                color: h.color.clone(),
                weekly_target: h.weekly_target,
                project_id: h.project_id,
            },
            None => HabitDraft {
                weekly_target: 3,
                project_id: project,
                ..Default::default()
            },
        };
        self.open_modal(Modal::Habit(id), window, cx);
        let (name, emoji) = (draft.name.clone(), draft.emoji.clone());
        self.habits.draft = draft;
        self.habits.emoji_input.update(cx, |i, cx| i.set_value(emoji, window, cx));
        self.habits.name_input.update(cx, |i, cx| {
            i.set_value(name, window, cx);
            i.focus(window, cx);
        });
        cx.notify();
    }

    pub fn submit_habit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Modal::Habit(id)) = self.modal.clone() else {
            return;
        };
        let mut draft = self.habits.draft.clone();
        draft.name = self.habits.name_input.read(cx).value().trim().to_string();
        draft.emoji = self
            .habits
            .emoji_input
            .read(cx)
            .value()
            .trim()
            .chars()
            .take(4)
            .collect();
        if draft.name.is_empty() {
            return;
        }
        let result = match id {
            Some(id) => self.store.update_habit(id, &draft).map(|_| id),
            None => self.store.add_habit(&draft),
        };
        match result {
            Ok(_) => {
                self.close_modal(window, cx);
                if id.is_none() && !matches!(&self.view, View::Filter(v) if v == "habits") {
                    if let Some(p) = draft.project_id
                        && self.view == View::Project(p)
                    {
                        // Stay in the project: its habits strip shows it.
                    } else {
                        self.navigate(View::Filter("habits".into()), window, cx);
                    }
                }
            }
            Err(err) => self.show_error(err, cx),
        }
    }

    pub fn render_habit_dialog(&mut self, id: Option<Id>, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let draft = self.habits.draft.clone();
        let can_submit = !self.habits.name_input.read(cx).value().trim().is_empty();
        let project_name = match draft.project_id.and_then(|p| self.store.project(p)) {
            Some(p) if p.is_inbox => "Inbox".to_string(),
            Some(p) => p.name.clone(),
            None => "No Project".to_string(),
        };
        let field = |label: &'static str, child: AnyElement| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .px(px(16.))
                .py(px(6.))
                .child(div().text_sm().text_color(t.text_muted).child(label))
                .child(child)
        };
        let target = draft.weekly_target.clamp(1, 7);
        self.dialog_frame("habit-dialog", 440., cx)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(px(46.))
                    .text_sm()
                    .font_weight(FontWeight::BOLD)
                    .child(if id.is_some() { "Edit Habit" } else { "New Habit" }),
            )
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .mx(px(16.))
                    .child(
                        div()
                            .w(px(56.))
                            .px(px(8.))
                            .py(px(8.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(t.border)
                            .bg(t.background)
                            .child(Input::new(&self.habits.emoji_input).appearance(false)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .px(px(10.))
                            .py(px(8.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(t.accent)
                            .bg(t.background)
                            .child(Input::new(&self.habits.name_input).appearance(false)),
                    ),
            )
            .child(div().h(px(8.)))
            .child(field(
                "Days per week",
                ui::stepper(
                    "habit-target",
                    if target == 7 { "Every day".to_string() } else { format!("{target}") },
                    |this, _, cx| {
                        let t = this.habits.draft.weekly_target.clamp(1, 7);
                        this.habits.draft.weekly_target = (t - 1).max(1);
                        cx.notify();
                    },
                    |this, _, cx| {
                        let t = this.habits.draft.weekly_target.clamp(1, 7);
                        this.habits.draft.weekly_target = (t + 1).min(7);
                        cx.notify();
                    },
                    cx,
                )
                .into_any_element(),
            ))
            .child(field(
                "Project",
                div()
                    .id("habit-project")
                    .child(ui::combo_value(project_name, cx))
                    .cursor_pointer()
                    .child(self.track_anchor("habit-project"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        let current = this.habits.draft.project_id;
                        let mut items = vec![
                            MenuItem::entry("No Project", |this, _, cx| {
                                this.habits.draft.project_id = None;
                                cx.notify();
                            })
                            .checked(current.is_none()),
                        ];
                        for p in this.store.sidebar_projects() {
                            let pid = p.id;
                            items.push(
                                MenuItem::entry(
                                    if p.is_inbox { "Inbox".to_string() } else { p.name.clone() },
                                    move |this, _, cx| {
                                        this.habits.draft.project_id = Some(pid);
                                        cx.notify();
                                    },
                                )
                                .checked(current == Some(pid)),
                            );
                        }
                        this.open_menu_below("habit-project", true, items, window, cx);
                    }))
                    .into_any_element(),
            ))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .px(px(16.))
                    .pt(px(8.))
                    .child({
                        let none = draft.color.is_empty();
                        div()
                            .id("habit-color-accent")
                            .size(px(22.))
                            .rounded_full()
                            .bg(t.accent)
                            .cursor_pointer()
                            .border_2()
                            .border_color(if none { t.text } else { t.accent })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.habits.draft.color.clear();
                                cx.notify();
                            }))
                    })
                    .children(crate::theme::ITEM_COLORS.iter().map(|(name, _)| {
                        let name: &'static str = name;
                        let c = item_color(name);
                        let current = draft.color == name;
                        div()
                            .id(SharedString::from(format!("habit-color-{name}")))
                            .size(px(22.))
                            .rounded_full()
                            .bg(c)
                            .cursor_pointer()
                            .border_2()
                            .border_color(if current { t.text } else { c })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.habits.draft.color = name.to_string();
                                cx.notify();
                            }))
                    })),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .p(px(16.))
                    .child(
                        div()
                            .id("habit-cancel")
                            .px(px(14.))
                            .py(px(6.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .bg(t.element_hover)
                            .hover(|s| s.bg(t.element_active))
                            .child("Cancel")
                            .on_click(cx.listener(|this, _, window, cx| this.close_modal(window, cx))),
                    )
                    .child(
                        div()
                            .id("habit-ok")
                            .px(px(14.))
                            .py(px(6.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .bg(t.accent)
                            .text_color(t.on_accent)
                            .when(!can_submit, |d| d.opacity(0.5))
                            .child(if id.is_some() { "Save" } else { "Add Habit" })
                            .on_click(cx.listener(|this, _, window, cx| this.submit_habit(window, cx))),
                    ),
            )
            .into_any_element()
    }

    pub fn render_delete_habit(&mut self, id: Id, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let name = self.store.habit(id).map(|h| h.name.clone()).unwrap_or_default();
        let ticks = self.store.habit_checks.get(&id).map_or(0, |d| d.len());
        self.dialog_frame("delete-habit", 400., cx)
            .p(px(16.))
            .gap(px(10.))
            .child(div().text_sm().font_weight(FontWeight::BOLD).child(format!("Delete “{name}”?")))
            .child(div().text_sm().text_color(t.text_muted).child(if ticks == 0 {
                "It has no ticked days.".to_string()
            } else {
                format!(
                    "This deletes its {ticks} ticked day{}. Archive it instead to keep its history.",
                    if ticks == 1 { "" } else { "s" }
                )
            }))
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .pt(px(6.))
                    .child(
                        div()
                            .id("delete-habit-cancel")
                            .px(px(14.))
                            .py(px(6.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .bg(t.element_hover)
                            .child("Cancel")
                            .on_click(cx.listener(|this, _, window, cx| this.close_modal(window, cx))),
                    )
                    .child(
                        div()
                            .id("delete-habit-ok")
                            .px(px(14.))
                            .py(px(6.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .bg(t.danger)
                            .text_color(gpui::white())
                            .child("Delete")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if let Err(err) = this.store.delete_habit(id) {
                                    this.show_error(err, cx);
                                }
                                this.close_modal(window, cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    // ----- project strip ----------------------------------------------------

    /// The habits strip above a project's tasks (§5.4), or nothing.
    pub fn render_project_habits(&mut self, project: Id, cx: &mut Context<Self>) -> Option<AnyElement> {
        let habits: Vec<Habit> = self
            .store
            .active_habits()
            .filter(|h| h.project_id == Some(project))
            .cloned()
            .collect();
        if habits.is_empty() {
            return None;
        }
        let t = theme(cx).clone();
        let today = today();
        let start = week_start(today, self.habit_sow(cx));
        let chips = habits.into_iter().map(|h| {
            let id = h.id;
            let color = self.habit_color(&h, cx);
            let checked = self.store.habit_checked(id, today);
            let count = self.store.habit_week_count(id, start);
            let target = h.weekly_target as usize;
            div()
                .id(SharedString::from(format!("project-habit-{id}")))
                .flex()
                .items_center()
                .gap(px(6.))
                .pl(px(8.))
                .pr(px(4.))
                .py(px(3.))
                .rounded(px(14.))
                .border_1()
                .border_color(t.border)
                .text_xs()
                .when(!h.emoji.is_empty(), |d| d.child(h.emoji.clone()))
                .child(h.name.clone())
                .child(
                    div()
                        .text_color(if count >= target { color } else { t.text_muted })
                        .child(format!("{}/{target}", count.min(target))),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("project-habit-today-{id}")))
                        .size(px(18.))
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .border_2()
                        .border_color(if checked { color } else { t.accent })
                        .when(checked, |d| d.bg(color).child(icon("check", px(11.), t.background)))
                        .tooltip(|w, cx| crate::sidebar::tooltip("Tick today", w, cx))
                        .on_click(cx.listener(move |this, _, _, cx| this.toggle_habit(id, today, cx))),
                )
        });
        Some(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(6.))
                .pb(px(10.))
                .child(
                    div()
                        .id("project-habits-open")
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .text_xs()
                        .text_color(t.text_muted)
                        .cursor_pointer()
                        .hover(|s| s.text_color(t.text))
                        .child(icon("target", px(13.), t.text_muted))
                        .child("Habits")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.navigate(View::Filter("habits".into()), window, cx)
                        })),
                )
                .children(chips)
                .into_any_element(),
        )
    }

    // ----- keyboard (§5.6) --------------------------------------------------

    pub fn in_habits_view(&self) -> bool {
        matches!(&self.view, View::Filter(v) if v == "habits")
    }

    /// Move the grid cursor by (rows, days).
    pub fn habits_move_cursor(&mut self, rows: i64, days: i64, cx: &mut Context<Self>) {
        let order: Vec<Id> = self.habit_groups().into_iter().flat_map(|(_, hs)| hs).map(|h| h.id).collect();
        if order.is_empty() {
            return;
        }
        let today_ix = week_days(self.habits_shown_week(cx))
            .iter()
            .position(|d| *d == today())
            .unwrap_or(6);
        let (row, col) = match self.habits.cursor {
            Some((id, col)) => match order.iter().position(|&h| h == id) {
                Some(row) => (row as i64 + rows, col as i64 + days),
                None => (0, today_ix as i64),
            },
            None => (0, today_ix as i64),
        };
        let row = row.clamp(0, order.len() as i64 - 1) as usize;
        let col = col.clamp(0, 6) as usize;
        self.habits.cursor = Some((order[row], col));
        cx.notify();
    }

    pub fn habits_toggle_cursor(&mut self, cx: &mut Context<Self>) {
        if self.habits.cursor.is_none() {
            self.habits_move_cursor(0, 0, cx);
        }
        if let Some((id, col)) = self.habits.cursor {
            let day = week_days(self.habits_shown_week(cx))[col];
            self.toggle_habit(id, day, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn week_labels() {
        let today = d("2026-11-20");
        assert_eq!(week_label(d("2026-11-16"), today), "Nov 16 – 22");
        assert_eq!(week_label(d("2026-11-30"), today), "Nov 30 – Dec 6");
        assert_eq!(week_label(d("2025-12-29"), today), "Dec 29 – Jan 4, 2026");
        assert_eq!(week_label(d("2025-06-02"), today), "Jun 2 – 8, 2025");
    }

    #[test]
    fn streak_labels() {
        assert_eq!(streak_label(0), "–");
        assert_eq!(streak_label(4), "4 wk");
    }
}
