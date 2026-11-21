//! Habits in team projects (`docs/HABITS.md` §9.3): share a week with the
//! team, and vouch for (or doubt) a teammate's week. Uses Teams' signed
//! events (`habit.week`, `habit.vouch`); days never leave this computer,
//! only the name, the week and the count.

use chrono::NaiveDate;
use gpui::{AnyElement, Context, SharedString, div, prelude::*, px};
use gpui_component::Sizable as _;
use gpui_component::button::{Button, ButtonVariants as _};

use crate::store::Id;
use crate::team::event::{Body, EventId};
use crate::team::view::TeamView;
use crate::ui::MenuItem;
use crate::workspace::Workspace;

/// How a shared week stands in the team.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shared {
    pub vouched: usize,
    pub doubted: usize,
}

fn hex(id: &EventId) -> String {
    crate::notary::to_hex(id)
}

/// The newest `habit.week` event for (`habit`, `week_start`), by anyone.
fn shared_week(view: &TeamView, habit: &str, week_start: &str) -> Option<EventId> {
    view.feed
        .iter()
        .filter(|f| f.kind == "habit.week")
        .filter(|f| {
            matches!(view.bodies.get(&f.id),
                Some(Body::HabitWeek { habit: h, week_start: w, .. }) if h == habit && w == week_start)
        })
        .max_by(|a, b| a.time.cmp(&b.time))
        .map(|f| f.id)
}

/// Applied vouches for a shared week: (vouched, doubted), and whether
/// `me` has answered.
pub fn vouches(view: &TeamView, week: &EventId, me: Option<crate::team::identity::IdentityId>) -> (Shared, bool) {
    let key = hex(week);
    let mut out = Shared::default();
    let mut mine = false;
    for f in view.feed.iter().filter(|f| f.kind == "habit.vouch" && f.applied) {
        if let Some(Body::HabitVouch { week, met }) = view.bodies.get(&f.id)
            && *week == key
        {
            if *met { out.vouched += 1 } else { out.doubted += 1 }
            mine |= me.is_some() && f.author == me;
        }
    }
    (out, mine)
}

impl Workspace {
    /// The team of a habit's project, if it's a team project.
    pub fn habit_team(&self, habit: Id) -> Option<Id> {
        let p = self.store.habit(habit)?.project_id?;
        Some(self.store.team_of_project(p).ok().flatten()?.id)
    }

    /// Whether this habit's week was shared, and its vouches.
    pub fn habit_shared(&self, habit: Id, start: NaiveDate) -> Option<Shared> {
        let team = self.habit_team(habit)?;
        let uuid = self.store.habit(habit)?.share_uuid.clone()?;
        let view = self.teams.views.get(&team)?;
        let week = shared_week(view, &uuid, &start.format("%Y-%m-%d").to_string())?;
        Some(vouches(view, &week, None).0)
    }

    /// The team entry of a habit's ⋮ menu.
    pub fn habit_team_menu(&self, habit: Id, start: NaiveDate) -> Vec<MenuItem> {
        if self.habit_team(habit).is_none() || self.teams.identity.is_none() {
            return vec![];
        }
        let again = self.habit_shared(habit, start).is_some();
        vec![
            MenuItem::Separator,
            MenuItem::entry(
                if again { "Share This Week Again" } else { "Share This Week with the Team" },
                move |this, _, cx| this.habit_share_week(habit, start, cx),
            )
            .icon("users", None),
        ]
    }

    pub fn habit_share_week(&mut self, habit: Id, start: NaiveDate, cx: &mut Context<Self>) {
        let Some(team) = self.habit_team(habit) else { return };
        let uuid = match self.store.habit_share_uuid(habit) {
            Ok(u) => u,
            Err(e) => return self.show_error(e, cx),
        };
        let Some(h) = self.store.habit(habit).cloned() else { return };
        let body = Body::HabitWeek {
            habit: uuid,
            name: h.name.clone(),
            week_start: start.format("%Y-%m-%d").to_string(),
            ticks: self.store.habit_week_count(habit, start) as u8,
            target: h.weekly_target,
        };
        self.team_with_session(team, cx, move |s, _| s.append(&body, None).map(drop));
        self.show_message(format!("Shared “{}” with the team", h.name), cx);
    }

    fn habit_vouch(&mut self, team: Id, week: EventId, met: bool, cx: &mut Context<Self>) {
        let body = Body::HabitVouch { week: hex(&week), met };
        self.team_with_session(team, cx, move |s, _| s.append(&body, None).map(drop));
    }

    /// The Activity feed's extra line and buttons for habit events.
    pub fn habit_feed_extra(
        &self,
        team: Id,
        view: &TeamView,
        id: &EventId,
        author: Option<crate::team::identity::IdentityId>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let me = self.teams.identity.as_ref().map(|i| i.id);
        let text_of = |w: &EventId| match view.bodies.get(w) {
            Some(Body::HabitWeek { name, week_start, ticks, target, .. }) => {
                let week = NaiveDate::parse_from_str(week_start, "%Y-%m-%d")
                    .map(|d| d.format("%b %-d").to_string())
                    .unwrap_or_else(|_| week_start.clone());
                format!(
                    "{name}, week of {week}: {ticks}/{target} days{}",
                    if ticks >= target { " · target met" } else { "" }
                )
            }
            _ => String::new(),
        };
        match view.bodies.get(id)? {
            Body::HabitWeek { .. } => {
                let (shared, answered) = vouches(view, id, me);
                let mine = me.is_some() && author == me;
                let week = *id;
                let summary = match (shared.vouched, shared.doubted) {
                    (0, 0) => String::new(),
                    (v, 0) => format!(" · {v} vouched"),
                    (v, d) => format!(" · {v} vouched, {d} doubted"),
                };
                Some(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_sm()
                        .child(format!("{}{summary}", text_of(id)))
                        .when(!mine && !answered && me.is_some(), |d| {
                            d.child(
                                Button::new(SharedString::from(format!("vouch-{}", hex(id))))
                                    .label("Vouch")
                                    .small()
                                    .outline()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.habit_vouch(team, week, true, cx)
                                    })),
                            )
                            .child(
                                Button::new(SharedString::from(format!("doubt-{}", hex(id))))
                                    .label("Doubt")
                                    .small()
                                    .ghost()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.habit_vouch(team, week, false, cx)
                                    })),
                            )
                        })
                        .into_any_element(),
                )
            }
            Body::HabitVouch { week, met } => {
                let w = crate::notary::from_hex32(week).ok()?;
                let whose = view
                    .feed
                    .iter()
                    .find(|f| f.id == w)
                    .and_then(|f| f.author)
                    .map(|a| view.name_of(&a))
                    .unwrap_or_else(|| "a member".into());
                Some(
                    div()
                        .text_sm()
                        .child(format!(
                            "{} {whose}'s {}",
                            if *met { "Vouched for" } else { "Doubted" },
                            text_of(&w)
                        ))
                        .into_any_element(),
                )
            }
            _ => None,
        }
    }
}
