//! Zed-style status bar ("info bar"): dense, muted, items on both ends.

use gpui::{Context, FontWeight, Window, div, prelude::*, px};

use crate::settings::Settings;
use crate::store::Store;
use crate::theme::{Appearance, StyleSet, filter_color};
use crate::ui::{self, icon, theme};
use crate::workspace::{Modal, PrefPage, View, Workspace};

impl Workspace {
    pub fn render_status_bar(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = theme(cx).clone();
        let settings = cx.global::<Settings>().clone();
        let overdue = self.store.overdue_count();
        let today = self.store.view_count("today") - overdue.min(self.store.view_count("today"));
        let item = |id: &'static str| {
            div()
                .id(id)
                .flex()
                .items_center()
                .gap(px(4.))
                .h(px(20.))
                .px(px(6.))
                .rounded(px(4.))
                .cursor_pointer()
                .hover(|s| s.bg(t.element_hover))
        };
        let today_date = crate::store::today();
        let done_today = self.store.completed_between(today_date, today_date);
        let goal = settings.daily_task_goal.max(1) as usize;
        let db_name = Store::db_path()
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let inline_feedback = self
            .toast
            .as_ref()
            .filter(|toast| !toast.floating)
            .map(|toast| (toast.message.clone(), toast.undo.is_some()));
        let inspector_active = self.inspector_open || settings.always_show_details_sidebar;

        div()
            .flex()
            .items_center()
            .justify_between()
            .h(px(26.))
            .px(px(4.))
            .flex_shrink_0()
            .bg(t.panel)
            .border_t_1()
            .border_color(t.border)
            .text_xs()
            .text_color(t.text_muted)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .min_w_0()
                    .child(
                        item("sb-sidebar")
                            .child(icon(
                                "panel-left",
                                px(14.),
                                if self.sidebar_visible(window) {
                                    t.accent
                                } else {
                                    t.text_muted
                                },
                            ))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.toggle_sidebar(window, cx)),
                            ),
                    )
                    .child(
                        item("sb-today")
                            .child(icon("star", px(12.), filter_color("today")))
                            .child(format!("{today} today"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.navigate(View::Filter("today".into()), window, cx)
                            })),
                    )
                    .when(overdue > 0, |d| {
                        d.child(
                            item("sb-overdue")
                                .text_color(t.danger)
                                .child(icon("alarm-clock", px(12.), t.danger))
                                .child(format!("{overdue} overdue"))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.navigate(View::Filter("today".into()), window, cx)
                                })),
                        )
                    })
                    .when_some(inline_feedback, |d, (msg, has_undo)| {
                        d.child(div().mx(px(4.)).w(px(1.)).h(px(12.)).bg(t.border))
                            .child(
                                div()
                                    .id("sb-feedback")
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .h(px(20.))
                                    .px(px(6.))
                                    .rounded(px(4.))
                                    .bg(t.element_hover)
                                    .text_color(t.text)
                                    .child(icon("circle-check", px(11.), t.accent))
                                    .child(div().truncate().max_w(px(320.)).child(msg))
                                    .when(has_undo, |f| {
                                        f.child(div().text_color(t.text_muted).child("·")).child(
                                            div()
                                                .id("sb-undo")
                                                .flex()
                                                .items_center()
                                                .gap(px(3.))
                                                .px(px(5.))
                                                .rounded(px(3.))
                                                .cursor_pointer()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(t.accent)
                                                .hover(|s| s.bg(t.element_active))
                                                .child(icon("undo-2", px(11.), t.accent))
                                                .child("Undo")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.perform_undo(cx)
                                                })),
                                        )
                                    }),
                            )
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .children(self.notarize_status_item(cx))
                    .children(self.team_status_item(cx))
                    .child(
                        item("sb-goal")
                            .child(icon(
                                "target",
                                px(12.),
                                if done_today >= goal {
                                    filter_color("today")
                                } else {
                                    t.text_muted
                                },
                            ))
                            .child(format!("{done_today}/{goal} done"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_modal(crate::workspace::Modal::Productivity, window, cx)
                            })),
                    )
                    .child(
                        item("sb-db")
                            .child(icon("hard-drive-download", px(12.), t.text_muted))
                            .child(format!("Local · {db_name}"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_modal(Modal::Preferences(PrefPage::Backups), window, cx)
                            })),
                    )
                    .child(
                        item("sb-theme")
                            .child(icon(
                                if t.is_dark { "moon" } else { "sun" },
                                px(12.),
                                t.text_muted,
                            ))
                            .child(if settings.system_appearance {
                                "System".to_string()
                            } else {
                                settings.appearance.short().to_string()
                            })
                            .on_click(cx.listener(|this, _, window, cx| {
                                // Cycle Light → Dark → Dark Blue (turns off "Use System Settings").
                                // Dark Blue only differs from Dark in the Classic set.
                                this.update_settings(window, cx, |s| {
                                    s.system_appearance = false;
                                    let classic = s.style_set == StyleSet::Classic;
                                    s.appearance = match s.appearance {
                                        Appearance::Light => Appearance::Dark,
                                        Appearance::Dark if classic => Appearance::DarkBlue,
                                        Appearance::Dark | Appearance::DarkBlue => {
                                            Appearance::Light
                                        }
                                    };
                                })
                            })),
                    )
                    .child(
                        item("sb-keys")
                            .child(icon("keyboard", px(12.), t.text_muted))
                            .child(div().font_weight(FontWeight::MEDIUM).child("F1"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_modal(Modal::Shortcuts, window, cx)
                            })),
                    )
                    .child(
                        ui::icon_button("sb-settings", "settings", cx)
                            .size(px(22.))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_modal(Modal::Preferences(PrefPage::Main), window, cx)
                            })),
                    )
                    .child(
                        item("sb-inspector")
                            .child(icon(
                                "panel-right",
                                px(14.),
                                if inspector_active {
                                    t.accent
                                } else {
                                    t.text_muted
                                },
                            ))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.inspector_open = !this.inspector_open;
                                cx.notify();
                            })),
                    ),
            )
    }
}
