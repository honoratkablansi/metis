//! Habit seals in the app (`docs/HABITS.md` §9.1): the menu entries, the
//! confirmation, the badge on the week, proof export and automatic seals.
//! Sending goes through Notarize's own submission and resume.

use chrono::{Days, NaiveDate};
use gpui::{AnyElement, Context, FontWeight, SharedString, div, prelude::*, px};

use crate::habit::week_start;
use crate::habit_seal::export_habit_proof;
use crate::notarize_ui::local_block_time;
use crate::settings::Settings;
use crate::store::{Id, NotarizationStatus, today};
use crate::ui::{MenuItem, icon, theme};
use crate::workspace::{Modal, Workspace};

fn week_name(start: NaiveDate, cx: &Context<Workspace>) -> String {
    let current = week_start(today(), cx.global::<Settings>().start_week);
    if start == current {
        "This Week".into()
    } else if start + Days::new(7) == current {
        "Last Week".into()
    } else {
        format!("Week of {}", start.format("%b %-d"))
    }
}

impl Workspace {
    /// Midnight entries of the Habits view's ⋮ menu.
    pub fn habits_view_midnight_menu(&self, cx: &Context<Self>) -> Vec<MenuItem> {
        let s = cx.global::<Settings>();
        if !s.notarize.enabled {
            return vec![];
        }
        let start = self.habits_shown_week(cx);
        let auto = s.habits_auto_seal;
        let blocker = self.notarize_blocker(cx).or_else(|| {
            (self.store.active_habits().next().is_none()).then(|| "No habits to seal".to_string())
        });
        vec![
            MenuItem::Separator,
            MenuItem::Header("Midnight".into()),
            MenuItem::entry(format!("Seal {}…", week_name(start, cx)), move |this, window, cx| {
                this.open_modal(Modal::SealWeek(start), window, cx)
            })
            .icon("stamp", None)
            .disabled(blocker),
            MenuItem::entry("Seal Each Week Automatically", |this, window, cx| {
                this.update_settings(window, cx, |s| s.habits_auto_seal = !s.habits_auto_seal);
            })
            .checked(auto),
        ]
    }

    /// Midnight entries of a habit's ⋮ menu: export the shown week's proof.
    pub fn habit_midnight_menu(&self, id: Id, cx: &Context<Self>) -> Vec<MenuItem> {
        let start = self.habits_shown_week(cx);
        let Some((seal, n)) = self.store.habit_seal(start) else {
            return vec![];
        };
        if !seal.leaves.iter().any(|l| l.habit_id == Some(id)) {
            return vec![];
        }
        let confirmed = n.status == NotarizationStatus::Confirmed;
        vec![
            MenuItem::Separator,
            MenuItem::entry(format!("Export Proof for {}…", week_name(start, cx)), move |this, _, cx| {
                this.habit_export_proof(id, start, cx)
            })
            .icon("file-up", None)
            .disabled((!confirmed).then_some("The seal isn't confirmed on-chain yet")),
        ]
    }

    pub fn habit_export_proof(&mut self, habit: Id, start: NaiveDate, cx: &mut Context<Self>) {
        let Some((seal, n)) = self.store.habit_seal(start) else {
            return;
        };
        let proof = match export_habit_proof(&seal, n, habit) {
            Ok(p) => p,
            Err(e) => return self.show_error(e, cx),
        };
        let json = match serde_json::to_vec_pretty(&proof) {
            Ok(j) => j,
            Err(e) => return self.show_error(e.into(), cx),
        };
        let name = self.store.habit(habit).map(|h| h.name.clone()).unwrap_or_default();
        let safe: String = name
            .chars()
            .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
            .collect::<String>()
            .trim_matches('-')
            .chars()
            .take(48)
            .collect();
        let file = format!(
            "{}-{}.metis-proof.json",
            if safe.is_empty() { "habit" } else { safe.as_str() },
            start.format("%Y-%m-%d")
        );
        self.save_proof_file(json, file, cx);
    }

    /// Freeze the week starting at `start` and send its seal.
    pub fn habits_seal_week(&mut self, start: NaiveDate, cx: &mut Context<Self>) {
        let Some(notary) = self.notarize.notary.clone() else {
            return self.show_error(anyhow::anyhow!("Notarize is off"), cx);
        };
        if let Some(why) = self.notarize_blocker(cx) {
            return self.show_error(anyhow::anyhow!(why), cx);
        }
        let config = notary.config().clone();
        let Some(contract) = config.contract_address.clone() else {
            return self.show_error(anyhow::anyhow!("no notary contract address is set"), cx);
        };
        let sow = cx.global::<Settings>().start_week;
        match self.store.prepare_habit_seal(start, sow, config.network.id(), &contract) {
            Ok(p) => {
                self.show_message(
                    format!("Sealing habits, week of {}… This usually takes under a minute.", start.format("%b %-d")),
                    cx,
                );
                self.notarize_submit(p.id, p.commitment, cx);
            }
            Err(e) => self.show_error(e, cx),
        }
    }

    /// Seal last week once it's over, when "Seal Each Week Automatically" is
    /// on and Notarize is ready. Called from the reminder loop.
    pub fn habits_auto_seal(&mut self, cx: &mut Context<Self>) {
        let s = cx.global::<Settings>();
        if !s.habits_auto_seal || !s.notarize.enabled {
            return;
        }
        let last = week_start(today(), s.start_week) - Days::new(7);
        if self.habits.auto_sealed == Some(last)
            || self.store.active_habits().next().is_none()
            || self.notarize_blocker(cx).is_some()
        {
            return;
        }
        // Tried once per week per run: a failure shows on the badge.
        self.habits.auto_sealed = Some(last);
        if self.store.habit_seal(last).is_none() {
            self.habits_seal_week(last, cx);
        }
    }

    /// "Sealed · Nov 22 18:04" next to the week, or nothing.
    pub fn render_seal_badge(&self, start: NaiveDate, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (_, n) = self.store.habit_seal(start)?;
        let t = theme(cx).clone();
        let busy = self.notarize.busy.contains(&n.id);
        let (label, color) = match n.status {
            NotarizationStatus::Confirmed => (
                format!("Sealed · {}", n.block_time_ms.map(local_block_time).unwrap_or_default()),
                t.text,
            ),
            NotarizationStatus::Failed if !busy => ("Seal failed".to_string(), t.danger),
            _ => ("Sealing…".to_string(), t.text_muted),
        };
        let id = n.id;
        let failed = n.status == NotarizationStatus::Failed && !busy;
        let tip = match (n.status, n.block_height, &n.error) {
            (NotarizationStatus::Confirmed, Some(h), _) => {
                format!("Recorded on Midnight in block {h}. Export a habit's proof from its ⋮ menu.")
            }
            (NotarizationStatus::Failed, _, Some(e)) => format!("{e} Click to try again."),
            _ => "Waiting for the transaction to be in a block".to_string(),
        };
        Some(
            div()
                .id(SharedString::from(format!("seal-badge-{id}")))
                .ml(px(8.))
                .flex()
                .items_center()
                .gap(px(5.))
                .px(px(8.))
                .py(px(2.))
                .rounded(px(10.))
                .border_1()
                .border_color(t.border)
                .text_xs()
                .text_color(color)
                .child(icon("stamp", px(12.), color))
                .child(label)
                .tooltip(move |w, cx| crate::sidebar::tooltip(&tip, w, cx))
                .when(failed, |d| {
                    d.cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| this.notarize_retry(id, cx)))
                })
                .into_any_element(),
        )
    }

    pub fn render_seal_dialog(&mut self, start: NaiveDate, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let habits = self.store.active_habits().count();
        let earlier = self.store.habit_seal(start).map(|(_, n)| n.created_at.clone());
        let blocker = self.notarize_blocker(cx);
        let ready = blocker.is_none();
        let para = |s: String| div().text_sm().text_color(t.text_muted).child(s);
        self.dialog_frame("seal-week", 460., cx)
            .p(px(18.))
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(icon("stamp", px(18.), t.accent))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .child(format!("Seal habits, week of {}", start.format("%b %-d, %Y"))),
                    ),
            )
            .child(para(format!(
                "Metis freezes the ticked days of your {habits} habit{} for this week and records a \
                 fingerprint on Midnight. Afterwards you can prove what you had ticked by then, \
                 one habit at a time, without showing the others.",
                if habits == 1 { "" } else { "s" }
            )))
            .child(para(
                "Public: a random-looking value, the time, and your Notarize wallet. Names and days \
                 never leave this computer unless you export a proof."
                    .into(),
            ))
            .child(para("It usually takes under a minute, plus a DUST fee.".into()))
            .when_some(earlier, |d, at| {
                d.child(para(format!(
                    "This week was already sealed ({at}). A new seal records the days as they are now."
                )))
            })
            .when_some(blocker, |d, why| {
                d.child(div().text_sm().text_color(t.danger).child(why))
            })
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .pt(px(6.))
                    .child(
                        div()
                            .id("seal-cancel")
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
                            .id("seal-ok")
                            .px(px(14.))
                            .py(px(6.))
                            .rounded(px(6.))
                            .bg(t.accent)
                            .text_color(t.on_accent)
                            .when(!ready, |d| d.opacity(0.5))
                            .when(ready, |d| d.cursor_pointer())
                            .child("Seal")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if this.notarize_blocker(cx).is_none() {
                                    this.close_modal(window, cx);
                                    this.habits_seal_week(start, cx);
                                }
                            })),
                    ),
            )
            .into_any_element()
    }
}
