//! Habit stakes in the app (`docs/HABITS.md` §9.4): stake on a habit, see
//! your stakes, referee others' weeks, and claim weeks nobody settled.
//! Testnet only: the stake contract runs on the Notarize network.

use gpui::{AnyElement, Context, FontWeight, SharedString, Window, div, prelude::*, px};

use crate::store::Id;
use crate::ui::MenuItem;
use crate::workspace::Workspace;

#[cfg(feature = "native")]
mod imp {
    use super::*;
    use gpui_component::input::Input;

    use crate::habit_stake::LocalStake;
    use crate::native::stake::{ForfeitTo, StakeContractView, StakeRequest};
    use crate::notarize::format_amount;
    use crate::notary::{from_hex32, to_hex};
    use crate::settings::Settings;
    use crate::stake::contract::{Outcome, Variant, referee_id};
    use crate::stake::program::Action;
    use crate::ui::{icon, theme};
    use crate::workspace::Modal;

    const STAR: u64 = 1_000_000;

    fn now_secs() -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs())
    }

    /// "15" or "2.5" tNIGHT → STAR.
    pub fn parse_tnight(s: &str) -> Option<u64> {
        let s = s.trim();
        let (whole, frac) = s.split_once('.').unwrap_or((s, ""));
        if whole.is_empty() && frac.is_empty() || frac.len() > 6 {
            return None;
        }
        let w: u64 = if whole.is_empty() { 0 } else { whole.parse().ok()? };
        let f: u64 = if frac.is_empty() { 0 } else { format!("{frac:0<6}").parse().ok()? };
        w.checked_mul(STAR)?.checked_add(f).filter(|v| *v > 0)
    }

    fn tnight(star: u128) -> String {
        format!("{} tNIGHT", format_amount(star, 6))
    }

    impl Workspace {
        fn stake_contract(&self, cx: &Context<Self>) -> Option<String> {
            cx.global::<Settings>().notarize.current().stake_contract.clone().filter(|c| !c.trim().is_empty())
        }

        fn stake_network(&self) -> Option<String> {
            Some(self.notarize.notary.as_ref()?.config().network.id().to_string())
        }

        /// Why staking isn't possible right now.
        fn stake_blocker(&self, cx: &Context<Self>) -> Option<String> {
            if let Some(b) = self.notarize_blocker(cx) {
                return Some(b);
            }
            if self.stake_network().as_deref() == Some("mainnet") {
                return Some("Stakes are for test networks only".into());
            }
            self.stake_contract(cx).is_none().then(|| "Set a stake contract in Habits ⋮ → Stakes…".into())
        }

        pub fn habit_stake_menu(&self, habit: Id, cx: &Context<Self>) -> Vec<MenuItem> {
            if !cx.global::<Settings>().notarize.enabled {
                return vec![];
            }
            vec![
                MenuItem::entry("Stake on This Habit…", move |this, window, cx| {
                    this.open_stake_dialog(habit, window, cx)
                })
                .icon("coins", None)
                .disabled(self.stake_blocker(cx)),
            ]
        }

        pub fn habits_view_stake_menu(&self, cx: &Context<Self>) -> Vec<MenuItem> {
            if !cx.global::<Settings>().notarize.enabled {
                return vec![];
            }
            vec![MenuItem::entry("Stakes…", |this, window, cx| {
                this.open_modal(Modal::Stakes, window, cx);
                let current = this.stake_contract(cx).unwrap_or_default();
                this.habits.stake_contract_input.update(cx, |i, cx| i.set_value(current, window, cx));
                this.stake_refresh(cx);
            })
            .icon("coins", None)]
        }

        fn open_stake_dialog(&mut self, habit: Id, window: &mut Window, cx: &mut Context<Self>) {
            self.open_modal(Modal::Stake(habit), window, cx);
            self.habits.stake_weeks = 4;
            self.habits.stake_lock = false;
            for i in [&self.habits.stake_amount_input, &self.habits.stake_referee_input, &self.habits.stake_forfeit_input] {
                i.update(cx, |i, cx| i.set_value("", window, cx));
            }
            self.habits.stake_amount_input.update(cx, |i, cx| i.focus(window, cx));
            self.stake_refresh(cx);
        }

        /// Read the stake contract back in the background.
        pub fn stake_refresh(&mut self, cx: &mut Context<Self>) {
            let (Some(notary), Some(address)) = (self.notarize.notary.clone(), self.stake_contract(cx)) else {
                return;
            };
            let task = cx.background_executor().spawn(async move { notary.stake_view(&address) });
            cx.spawn(async move |this, cx| {
                let result = task.await;
                let _ = this.update(cx, |this, cx| {
                    match result {
                        Ok(v) => {
                            this.habits.stake_view = Some(v);
                            this.habits.stake_error = None;
                        }
                        Err(e) => this.habits.stake_error = Some(e.to_string()),
                    }
                    cx.notify();
                });
            })
            .detach();
        }

        fn stake_busy(&mut self, what: &'static str, cx: &mut Context<Self>) -> bool {
            if self.habits.stake_busy.is_some() {
                self.show_message("A stake transaction is already on its way", cx);
                return false;
            }
            self.habits.stake_busy = Some(what);
            cx.notify();
            true
        }

        fn stake_submit(&mut self, habit: Id, window: &mut Window, cx: &mut Context<Self>) {
            let amount = self.habits.stake_amount_input.read(cx).value().to_string();
            let referee = self.habits.stake_referee_input.read(cx).value().trim().to_string();
            let forfeit = self.habits.stake_forfeit_input.read(cx).value().trim().to_string();
            let Some(per_week) = parse_tnight(&amount) else {
                return self.show_message("Enter an amount per week, like 5 or 2.5", cx);
            };
            let Ok(referee) = from_hex32(referee.trim_start_matches("0x")) else {
                return self.show_message("Paste the referee's id (64 hex characters)", cx);
            };
            let forfeit = if self.habits.stake_lock {
                ForfeitTo::Lock
            } else if forfeit.is_empty() {
                return self.show_message("Paste the address missed weeks go to, or choose Lock", cx);
            } else {
                ForfeitTo::Address(forfeit)
            };
            let (Some(notary), Some(address), Some(network)) =
                (self.notarize.notary.clone(), self.stake_contract(cx), self.stake_network())
            else {
                return;
            };
            if !self.stake_busy("Staking…", cx) {
                return;
            }
            let req = StakeRequest { per_week, weeks: self.habits.stake_weeks, referee, forfeit, grace: None, start: None };
            self.close_modal(window, cx);
            let total = u128::from(per_week) * u128::from(req.weeks);
            self.show_message(format!("Staking {}… Proving takes about a minute.", tnight(total)), cx);
            let addr = address.clone();
            let task = cx.background_executor().spawn(async move { notary.stake_create(&addr, &req) });
            cx.spawn(async move |this, cx| {
                let result = task.await;
                let _ = this.update(cx, |this, cx| {
                    this.habits.stake_busy = None;
                    match result {
                        Ok((id, landed)) => {
                            let record = LocalStake {
                                stake_id: id,
                                habit_id: Some(habit),
                                network,
                                contract: address,
                                tx_hash: Some(landed.landed.tx_hash.clone()),
                            };
                            if let Err(e) = this.store.add_habit_stake(&record) {
                                this.show_error(e, cx);
                            } else {
                                this.show_message(
                                    format!("Staked {} (block {})", tnight(total), landed.landed.block_height),
                                    cx,
                                );
                            }
                            this.stake_refresh(cx);
                        }
                        Err(e) => this.show_error(anyhow::anyhow!("staking failed: {e}"), cx),
                    }
                });
            })
            .detach();
        }

        fn stake_act(&mut self, action: Action, done: String, cx: &mut Context<Self>) {
            let (Some(notary), Some(address)) = (self.notarize.notary.clone(), self.stake_contract(cx)) else {
                return;
            };
            if !self.stake_busy("Sending…", cx) {
                return;
            }
            let task = cx.background_executor().spawn(async move { notary.stake_call(&address, action) });
            cx.spawn(async move |this, cx| {
                let result = task.await;
                let _ = this.update(cx, |this, cx| {
                    this.habits.stake_busy = None;
                    match result {
                        Ok(l) => this.show_message(format!("{done} (block {})", l.landed.block_height), cx),
                        Err(e) => this.show_error(anyhow::anyhow!("{e}"), cx),
                    }
                    this.stake_refresh(cx);
                });
            })
            .detach();
        }

        fn stake_deploy(&mut self, cx: &mut Context<Self>) {
            let Some(notary) = self.notarize.notary.clone() else { return };
            if !self.stake_busy("Deploying…", cx) {
                return;
            }
            self.show_message("Deploying a stake contract… This takes about a minute.", cx);
            let task = cx.background_executor().spawn(async move { notary.stake_deploy() });
            cx.spawn(async move |this, cx| {
                let result = task.await;
                let _ = this.update(cx, |this, cx| {
                    this.habits.stake_busy = None;
                    match result {
                        Ok(address) => {
                            this.notarize_set_stake_contract(Some(address.clone()), cx);
                            this.show_message(format!("Stake contract deployed: {address}"), cx);
                            this.stake_refresh(cx);
                        }
                        Err(e) => this.show_error(anyhow::anyhow!("{e}"), cx),
                    }
                });
            })
            .detach();
        }

        fn notarize_set_stake_contract(&mut self, address: Option<String>, cx: &mut Context<Self>) {
            let mut s = cx.global::<Settings>().clone();
            s.notarize.current_mut().stake_contract = address.map(|a| a.trim().trim_start_matches("0x").to_lowercase());
            s.save();
            cx.set_global(s);
            self.habits.stake_view = None;
            cx.notify();
        }

        /// "Staked 20 tNIGHT · 3 of 4 weeks to go" for a habit's newest
        /// stake that still holds NIGHT.
        pub fn habit_stake_badge(&self, habit: Id, cx: &Context<Self>) -> Option<String> {
            let view = self.habits.stake_view.as_ref()?;
            let network = self.stake_network()?;
            let stakes = self.store.habit_stakes(&network).ok()?;
            let local = stakes.iter().find(|s| s.habit_id == Some(habit) && s.contract == view.address)?;
            let stake = view.ledger.stake(&local.stake_id)?;
            let (held, _) = view.ledger.held(&local.stake_id)?;
            let left = (0..stake.weeks).filter(|k| view.ledger.outcome(&local.stake_id, *k).is_none()).count();
            let _ = cx;
            (held > 0).then(|| format!("staked {} · {left} of {} weeks to go", tnight(held), stake.weeks))
        }

        pub fn render_stake_dialog(&mut self, habit: Id, cx: &mut Context<Self>) -> AnyElement {
            let t = theme(cx).clone();
            let name = self.store.habit(habit).map(|h| h.name.clone()).unwrap_or_default();
            let weeks = self.habits.stake_weeks;
            let lock = self.habits.stake_lock;
            let per_week = parse_tnight(&self.habits.stake_amount_input.read(cx).value());
            let total = per_week.map(|p| u128::from(p) * u128::from(weeks));
            let label = |s: &'static str| div().text_sm().text_color(t.text_muted).child(s);
            let field = |child: AnyElement| {
                div().px(px(10.)).py(px(7.)).rounded(px(8.)).border_1().border_color(t.border).bg(t.background).child(child)
            };
            let busy = self.habits.stake_busy;
            let blocker = self.stake_blocker(cx);
            self.dialog_frame("stake-dialog", 480., cx)
                .p(px(18.))
                .gap(px(10.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(icon("coins", px(18.), t.accent))
                        .child(div().text_sm().font_weight(FontWeight::BOLD).child(format!("Stake on “{name}”"))),
                )
                .child(div().text_sm().text_color(t.text_muted).child(
                    "Lock tNIGHT for a number of weeks. Each week your referee says whether you met your \
                     target: met, that week's amount comes back; missed, it goes where you choose below. \
                     A week the referee doesn't settle within 2 days comes back to you.",
                ))
                .child(
                    div()
                        .flex()
                        .gap(px(12.))
                        .child(
                            div().flex_1().flex().flex_col().gap(px(4.)).child(label("tNIGHT per week")).child(field(
                                Input::new(&self.habits.stake_amount_input).appearance(false).into_any_element(),
                            )),
                        )
                        .child(div().flex().flex_col().gap(px(4.)).child(label("Weeks")).child(crate::ui::stepper(
                            "stake-weeks",
                            format!("{weeks}"),
                            |this, _, cx| {
                                this.habits.stake_weeks = this.habits.stake_weeks.saturating_sub(1).max(1);
                                cx.notify();
                            },
                            |this, _, cx| {
                                this.habits.stake_weeks = (this.habits.stake_weeks + 1).min(52);
                                cx.notify();
                            },
                            cx,
                        ))),
                )
                .child(label("Referee's id (they find it in Habits ⋮ → Stakes…)"))
                .child(field(Input::new(&self.habits.stake_referee_input).appearance(false).into_any_element()))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(label("Missed weeks go to"))
                        .child(
                            div()
                                .id("stake-forfeit-address")
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .cursor_pointer()
                                .text_sm()
                                .child(crate::ui::radio(!lock, cx))
                                .child("an address")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.habits.stake_lock = false;
                                    cx.notify();
                                })),
                        )
                        .child(
                            div()
                                .id("stake-forfeit-lock")
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .cursor_pointer()
                                .text_sm()
                                .child(crate::ui::radio(lock, cx))
                                .child("nobody (locked for good)")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.habits.stake_lock = true;
                                    cx.notify();
                                })),
                        ),
                )
                .when(!lock, |d| {
                    d.child(field(Input::new(&self.habits.stake_forfeit_input).appearance(false).into_any_element()))
                })
                .child(div().text_xs().text_color(t.text_muted).child(
                    "Public on Midnight: the amounts, the weeks, your wallet, the referee's id and each week's \
                     outcome. Never the habit. No early withdrawal. Test networks only.",
                ))
                .when_some(blocker, |d, b| d.child(div().text_sm().text_color(t.danger).child(b)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(8.))
                        .pt(px(4.))
                        .child(div().flex_1().text_sm().child(match total {
                            Some(t) => format!("Total {}", tnight(t)),
                            None => String::new(),
                        }))
                        .child(
                            div()
                                .id("stake-cancel")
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
                                .id("stake-ok")
                                .px(px(14.))
                                .py(px(6.))
                                .rounded(px(6.))
                                .cursor_pointer()
                                .bg(t.accent)
                                .text_color(t.on_accent)
                                .when(busy.is_some() || total.is_none(), |d| d.opacity(0.5))
                                .child("Stake")
                                .on_click(cx.listener(move |this, _, window, cx| this.stake_submit(habit, window, cx))),
                        ),
                )
                .into_any_element()
        }

        pub fn render_stakes_modal(&mut self, cx: &mut Context<Self>) -> AnyElement {
            let t = theme(cx).clone();
            let me = self.store.referee_secret().ok();
            let my_id = me.map(|s| to_hex(&referee_id(&s)));
            let view: Option<StakeContractView> = self.habits.stake_view.clone();
            let network = self.stake_network().unwrap_or_default();
            let local = self.store.habit_stakes(&network).unwrap_or_default();
            let now = now_secs();
            let v = Variant::Production;
            let busy = self.habits.stake_busy;
            let section = |s: &'static str| div().pt(px(8.)).text_sm().font_weight(FontWeight::BOLD).child(s);
            let small = |s: String| div().text_xs().text_color(t.text_muted).child(s);
            let button = |id: String, label: &'static str, primary: bool| {
                div()
                    .id(SharedString::from(id))
                    .px(px(10.))
                    .py(px(3.))
                    .rounded(px(6.))
                    .text_xs()
                    .cursor_pointer()
                    .when(primary, |d| d.bg(t.accent).text_color(t.on_accent))
                    .when(!primary, |d| d.bg(t.element_hover))
                    .child(label)
            };

            // Your stakes.
            let mut mine: Vec<AnyElement> = vec![];
            if let Some(view) = &view {
                for l in local.iter().filter(|l| l.contract == view.address) {
                    let Some(s) = view.ledger.stake(&l.stake_id) else { continue };
                    let name = l.habit_id.and_then(|h| self.store.habit(h)).map(|h| h.name.clone()).unwrap_or("A habit".into());
                    let id = l.stake_id;
                    let weeks: Vec<AnyElement> = (0..s.weeks)
                        .map(|k| {
                            let outcome = view.ledger.outcome(&id, k);
                            let grace_end = s.grace_end(v, k).unwrap_or(u64::MAX);
                            let week_end = s.week_end(v, k).unwrap_or(u64::MAX);
                            let (text, color) = match outcome {
                                Some(Outcome::Met) => ("met", t.text),
                                Some(Outcome::Expired) => ("back", t.text),
                                Some(Outcome::Missed) => ("missed", t.danger),
                                None if now >= grace_end => ("claim", t.accent),
                                None if now >= week_end => ("to settle", t.text_muted),
                                None => ("ahead", t.text_muted),
                            };
                            let claim = outcome.is_none() && now >= grace_end && busy.is_none();
                            div()
                                .id(SharedString::from(format!("stake-week-{}-{k}", to_hex(&id))))
                                .px(px(6.))
                                .py(px(2.))
                                .rounded(px(4.))
                                .border_1()
                                .border_color(t.border)
                                .text_xs()
                                .text_color(color)
                                .child(format!("W{} {text}", k + 1))
                                .when(claim, |d| {
                                    d.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                                        this.stake_act(Action::Expire { id, k }, format!("Week {} came back", k + 1), cx)
                                    }))
                                })
                                .into_any_element()
                        })
                        .collect();
                    let (held, _) = view.ledger.held(&id).unwrap_or((0, 0));
                    mine.push(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .py(px(6.))
                            .child(div().text_sm().child(format!(
                                "{name} · {} a week × {} · {} held",
                                tnight(u128::from(s.per_week)),
                                s.weeks,
                                tnight(held)
                            )))
                            .child(div().flex().flex_wrap().gap(px(4.)).children(weeks))
                            .into_any_element(),
                    );
                }
            }

            // Weeks you referee.
            let mut referee_rows: Vec<AnyElement> = vec![];
            if let (Some(view), Some(secret)) = (&view, me) {
                let rid = referee_id(&secret);
                for (id, s) in view.ledger.stakes.iter().filter(|(_, s)| s.referee == rid) {
                    for k in 0..s.weeks {
                        let open = view.ledger.outcome(id, k).is_none()
                            && now >= s.week_end(v, k).unwrap_or(u64::MAX)
                            && now < s.grace_end(v, k).unwrap_or(0);
                        if !open {
                            continue;
                        }
                        let id = *id;
                        let short = to_hex(&id)[..8].to_string();
                        referee_rows.push(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .py(px(4.))
                                .child(div().flex_1().text_sm().child(format!(
                                    "Stake {short}… week {} · {}",
                                    k + 1,
                                    tnight(u128::from(s.per_week))
                                )))
                                .child(button(format!("ref-met-{short}-{k}"), "Met", true).on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.stake_act(Action::Settle { id, k, met: true, referee_secret: secret }, format!("Week {} settled: met", k + 1), cx)
                                    },
                                )))
                                .child(button(format!("ref-missed-{short}-{k}"), "Missed", false).on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.stake_act(Action::Settle { id, k, met: false, referee_secret: secret }, format!("Week {} settled: missed", k + 1), cx)
                                    },
                                )))
                                .into_any_element(),
                        );
                    }
                }
            }

            self.dialog_frame("stakes-modal", 560., cx)
                .p(px(18.))
                .gap(px(6.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(icon("coins", px(18.), t.accent))
                        .child(div().flex_1().text_sm().font_weight(FontWeight::BOLD).child("Stakes"))
                        .when_some(busy, |d, b| d.child(small(b.to_string()))),
                )
                .child(section("Stake contract"))
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .px(px(10.))
                                .py(px(6.))
                                .rounded(px(8.))
                                .border_1()
                                .border_color(t.border)
                                .bg(t.background)
                                .child(Input::new(&self.habits.stake_contract_input).appearance(false)),
                        )
                        .child(button("stake-contract-save".into(), "Use", false).on_click(cx.listener(|this, _, _, cx| {
                            let v = this.habits.stake_contract_input.read(cx).value().trim().to_string();
                            this.notarize_set_stake_contract((!v.is_empty()).then_some(v), cx);
                            this.stake_refresh(cx);
                        })))
                        .when(network == "undeployed", |d| {
                            d.child(button("stake-contract-deploy".into(), "Deploy", false).on_click(cx.listener(
                                |this, _, _, cx| this.stake_deploy(cx),
                            )))
                        }),
                )
                .child(small(match (&view, &self.habits.stake_error) {
                    (Some(v), _) => format!("Checked: final, matches this Metis · holds {}", tnight(v.night_balance)),
                    (None, Some(e)) => e.clone(),
                    (None, None) => "Paste the address of a stake contract on this network.".into(),
                }))
                .child(section("Your stakes"))
                .children(if mine.is_empty() {
                    vec![small("None yet. Stake from a habit's ⋮ menu.".into()).into_any_element()]
                } else {
                    mine
                })
                .child(section("You referee"))
                .child(small(format!("Your referee id: {}", my_id.unwrap_or_default())))
                .children(if referee_rows.is_empty() {
                    vec![small("No weeks to settle right now.".into()).into_any_element()]
                } else {
                    referee_rows
                })
                .child(
                    div().flex().justify_end().pt(px(8.)).child(
                        button("stakes-close".into(), "Close", false)
                            .on_click(cx.listener(|this, _, window, cx| this.close_modal(window, cx))),
                    ),
                )
                .into_any_element()
        }
    }

    #[cfg(test)]
    mod tests {
        use super::parse_tnight;

        #[test]
        fn amounts() {
            assert_eq!(parse_tnight("5"), Some(5_000_000));
            assert_eq!(parse_tnight("2.5"), Some(2_500_000));
            assert_eq!(parse_tnight(".000001"), Some(1));
            assert_eq!(parse_tnight("0"), None);
            assert_eq!(parse_tnight("1.0000001"), None);
            assert_eq!(parse_tnight("abc"), None);
            assert_eq!(parse_tnight(""), None);
        }
    }
}

#[cfg(not(feature = "native"))]
impl Workspace {
    pub fn habit_stake_menu(&self, _habit: Id, _cx: &Context<Self>) -> Vec<MenuItem> {
        vec![]
    }
    pub fn habits_view_stake_menu(&self, _cx: &Context<Self>) -> Vec<MenuItem> {
        vec![]
    }
    pub fn habit_stake_badge(&self, _habit: Id, _cx: &Context<Self>) -> Option<String> {
        None
    }
    pub fn render_stake_dialog(&mut self, _habit: Id, _cx: &mut Context<Self>) -> AnyElement {
        div().into_any_element()
    }
    pub fn render_stakes_modal(&mut self, _cx: &mut Context<Self>) -> AnyElement {
        div().into_any_element()
    }
}

#[allow(unused_imports)]
use {FontWeight as _, SharedString as _, Window as _};
