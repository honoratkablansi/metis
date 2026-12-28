//! Task details panel:
//! a top bar (pin · ⋮ · close), a boxed Title, a Properties grid of tiles
//! (Status, Section, Date, Priority, Labels, Reminders, Deadline), a boxed
//! Description (expandable), Sub-tasks and Attachments.
//!
//! It slides over the dimmed content when opened from a card or a row; with
//! "Always Show Details Sidebar" it is a fixed right column instead.

use chrono::{Datelike, Days, NaiveDate, Weekday};
use gpui::{AnyElement, Context, FontWeight, SharedString, Window, div, prelude::*, px};
use gpui_component::input::Input;

use crate::content::{format_time, friendly_date, time_menu};
use crate::notarize_ui::local_block_time;
use crate::notary;
use crate::settings::{ClockFormat, Settings};
use crate::store::{Id, Item, NotarizationStatus, today};
use crate::ui::{self, MenuItem, icon, theme};
use crate::workspace::{DetailTab, Modal, PrefPage, View, Workspace};

pub const PANEL_WIDTH: f32 = 360.;

fn priority_text(p: u8) -> &'static str {
    match p {
        1 => "Priority 1: High",
        2 => "Priority 2: Medium",
        3 => "Priority 3: Low",
        _ => "Priority 4: None",
    }
}

/// "Today, 14:00" / "Tomorrow" / "Nov 22, 18:00".
fn date_text(item: &Item, clock: ClockFormat) -> Option<String> {
    let due = item.due?;
    let day = friendly_date(due);
    Some(match item.due_time {
        Some(t) => format!("{day}, {}", format_time(t, clock)),
        None => day,
    })
}

fn next_weekday(from: NaiveDate, day: Weekday) -> NaiveDate {
    let delta =
        (7 + day.num_days_from_monday() as i64 - from.weekday().num_days_from_monday() as i64) % 7;
    from + Days::new(if delta == 0 { 7 } else { delta as u64 })
}

/// Date presets, then times, then "No Date".
fn date_menu(id: Id, clock: ClockFormat) -> Vec<MenuItem> {
    let today = today();
    let set = |label: &str, icon_name: &'static str, d: Option<NaiveDate>| {
        MenuItem::entry(label.to_string(), move |this: &mut Workspace, _, cx| {
            this.edit_item(id, cx, |i| {
                i.due = d;
                if d.is_none() {
                    i.due_time = None;
                }
            })
        })
        .icon(icon_name, None)
    };
    let mut items = vec![
        MenuItem::Header("Date".into()),
        set("Today", "star", Some(today)),
        set("Tomorrow", "sun", Some(today + Days::new(1))),
        set(
            "This Weekend",
            "calendar",
            Some(next_weekday(today - Days::new(1), Weekday::Sat)),
        ),
        set(
            "Next Week",
            "calendar-days",
            Some(next_weekday(today, Weekday::Mon)),
        ),
        MenuItem::Separator,
    ];
    items.extend(time_menu(id, clock));
    items.push(MenuItem::Separator);
    items.push(set("No Date", "x", None));
    items
}

fn deadline_menu(id: Id) -> Vec<MenuItem> {
    let today = today();
    let end_of_month = {
        let (y, m) = if today.month() == 12 {
            (today.year() + 1, 1)
        } else {
            (today.year(), today.month() + 1)
        };
        NaiveDate::from_ymd_opt(y, m, 1)
            .map(|d| d - Days::new(1))
            .unwrap_or(today)
    };
    let set = |label: &str, d: Option<NaiveDate>| {
        MenuItem::entry(label.to_string(), move |this: &mut Workspace, _, cx| {
            this.edit_item(id, cx, |i| i.deadline = d)
        })
        .icon(if d.is_some() { "clock-fading" } else { "x" }, None)
    };
    vec![
        MenuItem::Header("Deadline".into()),
        set("Today", Some(today)),
        set("Tomorrow", Some(today + Days::new(1))),
        set("Next Week", Some(next_weekday(today, Weekday::Mon))),
        set("In Two Weeks", Some(today + Days::new(14))),
        set("End of Month", Some(end_of_month)),
        MenuItem::Separator,
        set("No Deadline", None),
    ]
}

impl Workspace {
    /// Section heading with an optional trailing button.
    fn panel_heading(
        &self,
        title: &'static str,
        trailing: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let t = theme(cx);
        div()
            .flex()
            .items_center()
            .h(px(28.))
            .mt(px(10.))
            .child(
                div()
                    .flex_1()
                    .text_sm()
                    .font_weight(FontWeight::BOLD)
                    .text_color(t.text)
                    .child(title),
            )
            .children(trailing)
    }

    /// White rounded box used for Title, Description, Sub-tasks, Attachments.
    fn panel_box(&self, cx: &mut Context<Self>) -> gpui::Div {
        let t = theme(cx);
        div()
            .p(px(12.))
            .rounded(px(10.))
            .bg(t.elevated)
            .border_1()
            .border_color(t.border_variant)
            .shadow_sm()
    }

    /// One property tile: icon, bold label, muted value; opens a menu.
    pub(crate) fn tile(
        &self,
        key: &'static str,
        icon_name: &'static str,
        label: &'static str,
        value: String,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let t = theme(cx).clone();
        div()
            .id(key)
            .flex()
            .items_center()
            .gap(px(10.))
            .h(px(48.))
            .px(px(12.))
            .rounded(px(10.))
            .bg(t.elevated)
            .border_1()
            .border_color(t.border_variant)
            .shadow_sm()
            .relative()
            .cursor_pointer()
            .hover(|s| s.border_color(t.border))
            .child(self.track_anchor(key))
            .child(icon(icon_name, px(18.), t.text))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::BOLD)
                            .text_color(t.text)
                            .child(label),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(t.text_muted)
                            .truncate()
                            .child(value),
                    ),
            )
    }

    /// Ask for files and attach them to `id`.
    pub fn attach_files(&mut self, id: Id, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Attach".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                for path in paths {
                    if let Err(err) = this.store.add_attachment(id, &path.to_string_lossy()) {
                        this.show_error(err, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn close_details(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_edit(window, cx);
        self.detail_item = None;
        self.editing = None;
        cx.notify();
    }

    pub fn render_detail_panel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = theme(cx).clone();
        let settings = cx.global::<Settings>().clone();
        let clock = settings.clock_format;
        let Some(item) = self.detail_item.and_then(|id| self.store.item(id).cloned()) else {
            return self.render_project_overview(window, cx);
        };
        if self.editing != Some(item.id) {
            self.begin_edit(item.id, window, cx);
        }
        let id = item.id;
        let is_team_task = self.team_task_of(id).is_some();
        if self.detail_tab == DetailTab::Thread && !is_team_task {
            self.detail_tab = DetailTab::Subtasks;
        }
        let show_overview_back = settings.always_show_details_sidebar || self.inspector_open;

        // ----- top bar: [← Overview] ... pin · ⋮ · close
        let top = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(2.))
            .h(px(44.))
            .px(px(8.))
            .child(if show_overview_back {
                div()
                    .id("panel-back-overview")
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .px(px(8.))
                    .py(px(4.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.text_muted)
                    .hover(|s| s.bg(t.element_hover).text_color(t.text))
                    .child(icon("chevron-left", px(13.), t.text_muted))
                    .child("Overview")
                    .on_click(cx.listener(|this, _, window, cx| this.close_details(window, cx)))
                    .into_any_element()
            } else {
                div().into_any_element()
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .child(
                        ui::icon_button("panel-pin", "pin", cx)
                            .when(item.pinned, |d| d.bg(t.element_selected))
                            .tooltip(|w, cx| crate::sidebar::tooltip("Pin", w, cx))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.edit_item(id, cx, |i| i.pinned = !i.pinned)
                            })),
                    )
                    .child(
                        ui::icon_button("panel-more", "ellipsis-vertical", cx)
                            .relative()
                            .child(self.track_anchor("panel-more"))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let checked = this.store.item(id).is_some_and(|i| i.checked);
                                let mut items = vec![
                                    MenuItem::entry(
                                        if checked {
                                            "Mark as Not Done"
                                        } else {
                                            "Complete"
                                        },
                                        move |this, _, cx| this.toggle_checked(id, cx),
                                    )
                                    .icon("circle-check", None),
                                    MenuItem::Separator,
                                ];
                                items.extend(this.move_menu(id));
                                items.push(MenuItem::Separator);
                                if let Some(entry) =
                                    this.notarize_menu_entry(crate::notary::Target::Task(id), cx)
                                {
                                    items.push(entry);
                                    items.push(MenuItem::Separator);
                                }
                                items.push(
                                    MenuItem::entry("Delete Task", move |this, window, cx| {
                                        this.close_details(window, cx);
                                        this.delete_item(id, cx)
                                    })
                                    .icon("trash-2", None)
                                    .danger(),
                                );
                                this.open_menu_below("panel-more", true, items, window, cx);
                            })),
                    )
                    // Pinned column with the title bar hidden: the window buttons sit
                    // at the far right, here.
                    .when(
                        settings.always_show_details_sidebar && !crate::title_bar::visible(&settings),
                        |d| d.children(self.window_controls(window, cx)),
                    )
                    .when(!settings.always_show_details_sidebar, |d| {
                        d.child(
                            ui::icon_button("panel-close", "log-out", cx)
                                .tooltip(|w, cx| crate::sidebar::tooltip("Close  Esc", w, cx))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.inspector_open = false;
                                    this.close_details(window, cx);
                                })),
                        )
                    }),
            );

        // ----- properties
        let project = self.store.project(item.project_id);
        let section_name = item
            .section_id
            .and_then(|s| self.store.section(s))
            .map(|s| s.name.clone())
            .unwrap_or_else(|| "No Section".into());
        let labels: Vec<String> = item
            .labels
            .iter()
            .filter_map(|l| self.store.label(*l).map(|l| l.name.clone()))
            .collect();
        let reminders: Vec<String> = self
            .store
            .reminders_of(id)
            .iter()
            .filter(|r| !r.fired)
            .map(|r| {
                format!(
                    "{} {}",
                    friendly_date(r.remind_at.date()),
                    format_time(r.remind_at.time(), clock)
                )
            })
            .collect();
        let project_id = item.project_id;
        let sections: Vec<(Id, String)> = self
            .store
            .sections_of(project_id)
            .into_iter()
            .map(|s| (s.id, s.name.clone()))
            .collect();

        let status = self
            .tile(
                "tile-status",
                "circle-check",
                "Status",
                if item.checked {
                    "Completed".into()
                } else {
                    "To Do".into()
                },
                cx,
            )
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_checked(id, cx)));
        let section = self
            .tile(
                "tile-section",
                "circle-arrow-right",
                "Section",
                section_name,
                cx,
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                let mut items = vec![
                    MenuItem::Header("Section".into()),
                    MenuItem::entry("No Section", move |this, _, cx| {
                        let _ = this.store.move_item(id, project_id, None, None);
                        cx.notify();
                    })
                    .icon("list", None),
                ];
                for (sid, name) in sections.clone() {
                    items.push(
                        MenuItem::entry(name, move |this, _, cx| {
                            let _ = this.store.move_item(id, project_id, Some(sid), None);
                            cx.notify();
                        })
                        .icon("list", None),
                    );
                }
                this.open_menu_below("tile-section", true, items, window, cx);
            }));
        let date = self
            .tile(
                "tile-date",
                "calendar-clock",
                "Date",
                date_text(&item, clock).unwrap_or_else(|| "No date".into()),
                cx,
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_menu_below("tile-date", false, date_menu(id, clock), window, cx)
            }));
        let priority = self
            .tile(
                "tile-priority",
                "flag",
                "Priority",
                priority_text(item.priority).into(),
                cx,
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                let t = theme(cx).clone();
                let items = (1..=4u8)
                    .map(|p| {
                        MenuItem::entry(priority_text(p), move |this: &mut Workspace, _, cx| {
                            this.edit_item(id, cx, |i| i.priority = p)
                        })
                        .icon("flag", Some(t.priority_color(p)))
                    })
                    .collect();
                this.open_menu_below("tile-priority", true, items, window, cx)
            }));
        let labels_tile = self
            .tile(
                "tile-labels",
                "tag",
                "Labels",
                if labels.is_empty() {
                    "Add Labels".into()
                } else {
                    labels.join(", ")
                },
                cx,
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                let items = this.label_menu(id);
                this.open_menu_below("tile-labels", false, items, window, cx)
            }));
        let reminders_tile = self
            .tile(
                "tile-reminders",
                "alarm-clock",
                "Reminders",
                if reminders.is_empty() {
                    "Add Reminders".into()
                } else {
                    reminders.join(", ")
                },
                cx,
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                let items = this.reminder_menu(id, clock);
                this.open_menu_below("tile-reminders", true, items, window, cx)
            }));
        let deadline = self
            .tile(
                "tile-deadline",
                "clock-fading",
                "Deadline",
                item.deadline
                    .map(friendly_date)
                    .unwrap_or_else(|| "What is the latest it can be done?".into()),
                cx,
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.open_menu_below("tile-deadline", false, deadline_menu(id), window, cx)
            }));
        let notarized = self.notarize_tile(id, cx);
        let grid_row = |a: AnyElement, b: AnyElement| {
            div()
                .flex()
                .gap(px(10.))
                .child(div().flex_1().min_w_0().child(a))
                .child(div().flex_1().min_w_0().child(b))
        };
        let properties = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(grid_row(
                status.into_any_element(),
                section.into_any_element(),
            ))
            .child(grid_row(
                date.into_any_element(),
                priority.into_any_element(),
            ))
            .child(grid_row(
                labels_tile.into_any_element(),
                reminders_tile.into_any_element(),
            ))
            .child(grid_row(
                deadline.into_any_element(),
                notarized.unwrap_or_else(|| div().into_any_element()),
            ));

        let team_section = self.team_detail_section(id, cx);
        let (team_comments, team_att_count, _) = self.team_task_counts(id);
        let team_attachments = self.team_attachments_of(id);
        let notarizations: Vec<_> = self
            .store
            .notarizations_of_item(id)
            .into_iter()
            .cloned()
            .collect();
        let confirmed_proofs = notarizations
            .iter()
            .filter(|n| n.status == NotarizationStatus::Confirmed)
            .count();

        // ----- description
        // While the large editor is open it owns the input; show the text here.
        let in_dialog = matches!(self.modal, Some(Modal::Description(_)));
        let description: AnyElement = if in_dialog {
            div()
                .px(px(12.))
                .py(px(4.))
                .whitespace_normal()
                .child(self.description_input.read(cx).value().to_string())
                .into_any_element()
        } else {
            Input::new(&self.description_input)
                .appearance(false)
                .into_any_element()
        };

        // ----- sub-tasks
        let subtasks: Vec<Item> = self.store.children(id).into_iter().cloned().collect();
        // Each sub-task is its own card: checkbox, title, one-line
        // description (full text in a tooltip).
        let subtask_rows: Vec<AnyElement> = subtasks
            .iter()
            .map(|sub| {
                let sid = sub.id;
                let chip = self.due_chip(sub, cx);
                let description = sub.description.trim().to_string();
                let tip = description.clone();
                div()
                    .id(SharedString::from(format!("panel-sub-{sid}")))
                    .flex()
                    .items_start()
                    .gap(px(10.))
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(px(10.))
                    .bg(t.elevated)
                    .border_1()
                    .border_color(t.border_variant)
                    .shadow_sm()
                    .cursor_pointer()
                    .hover(|s| s.border_color(t.border))
                    .child(div().pt(px(1.)).child(self.checkbox(sub, cx)))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .child(
                                div()
                                    .w_full()
                                    .text_sm()
                                    .when(sub.checked, |d| {
                                        d.text_color(t.text_muted).line_through()
                                    })
                                    .child(sub.content.clone()),
                            )
                            .when(!description.is_empty(), |d| {
                                d.child(
                                    div()
                                        .w_full()
                                        .text_xs()
                                        .line_height(px(16.))
                                        .text_color(t.text_muted)
                                        .line_clamp(1)
                                        .child(description.replace('\n', " ")),
                                )
                            }),
                    )
                    .children(chip)
                    .when(!tip.is_empty(), |d| {
                        d.tooltip(move |w, cx| crate::sidebar::tooltip(&tip, w, cx))
                    })
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.open_details(sid, window, cx)),
                    )
                    .into_any_element()
            })
            .collect();

        // ----- attachments
        let attachments: Vec<(Id, String)> = self
            .store
            .attachments_of(id)
            .iter()
            .map(|a| (a.id, a.path.clone()))
            .collect();
        let attachment_rows: Vec<AnyElement> = attachments
            .into_iter()
            .map(|(aid, path)| {
                let name = std::path::Path::new(&path)
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| path.clone());
                let missing = !std::path::Path::new(&path).exists();
                let open_path = path.clone();
                div()
                    .id(SharedString::from(format!("attachment-{aid}")))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .h(px(32.))
                    .px(px(4.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(t.element_hover))
                    .child(icon("file", px(15.), t.text_muted))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .when(missing, |d| d.text_color(t.danger))
                            .child(if missing {
                                format!("{name} (missing)")
                            } else {
                                name
                            }),
                    )
                    .child(
                        ui::icon_button(
                            SharedString::from(format!("attachment-remove-{aid}")),
                            "x",
                            cx,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if let Err(err) = this.store.delete_attachment(aid) {
                                this.show_error(err, cx);
                            }
                            cx.notify();
                        })),
                    )
                    .tooltip(move |w, cx| crate::sidebar::tooltip("Open", w, cx))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.open_url(&format!("file://{open_path}"));
                    }))
                    .into_any_element()
            })
            .collect();
        let local_att_count = attachment_rows.len();
        let total_att_count = local_att_count + team_att_count;
        let sub_total = subtasks.len();
        let sub_done = subtasks.iter().filter(|c| c.checked).count();
        let team_attachment_rows: Vec<AnyElement> = team_attachments
            .into_iter()
            .enumerate()
            .map(|(ix, (team_id, blob, sha, name, size))| {
                let save_name = name.clone();
                div()
                    .id(("team-att-row", ix))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(34.))
                    .px(px(6.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(t.element_hover))
                    .child(icon("shield-check", px(14.), t.accent))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .child(name),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(t.text_muted)
                            .child(crate::team_ui::human_bytes(size)),
                    )
                    .child(icon("download", px(13.), t.text_muted))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.team_save_attachment_from_detail(
                            team_id,
                            blob.clone(),
                            sha.clone(),
                            save_name.clone(),
                            cx,
                        );
                    }))
                    .into_any_element()
            })
            .collect();
        let empty_note = |text: &'static str| {
            div()
                .flex()
                .justify_center()
                .py(px(12.))
                .text_xs()
                .text_color(t.text_muted)
                .child(text)
        };

        // Taskk-inspired compact tabbed lower section:
        // Sub-tasks | Thread (teams) | Attachments | Proof
        let active_tab = self.detail_tab;
        let tab_btn = |tab: DetailTab,
                       tab_id: &'static str,
                       label: &'static str,
                       badge: Option<String>,
                       cx: &mut Context<Self>| {
            let active = active_tab == tab;
            div()
                .id(tab_id)
                .flex()
                .items_center()
                .gap(px(4.))
                .px(px(8.))
                .py(px(5.))
                .rounded(px(6.))
                .cursor_pointer()
                .text_xs()
                .font_weight(if active {
                    FontWeight::BOLD
                } else {
                    FontWeight::MEDIUM
                })
                .when(active, |d| {
                    d.bg(t.elevated)
                        .border_1()
                        .border_color(t.border)
                        .text_color(t.text)
                })
                .when(!active, |d| {
                    d.text_color(t.text_muted)
                        .hover(|s| s.bg(t.element_hover).text_color(t.text))
                })
                .child(label)
                .when_some(badge, |d, b| {
                    d.child(
                        div()
                            .px(px(4.))
                            .rounded(px(8.))
                            .bg(if active {
                                t.element_selected
                            } else {
                                t.element_hover
                            })
                            .text_color(if active { t.accent } else { t.text_muted })
                            .child(b),
                    )
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.detail_tab = tab;
                    cx.notify();
                }))
        };

        let tabs_bar = div()
            .flex()
            .items_center()
            .gap(px(4.))
            .mt(px(12.))
            .p(px(3.))
            .rounded(px(8.))
            .bg(t.background.opacity(0.6))
            .border_1()
            .border_color(t.border_variant)
            .child(tab_btn(
                DetailTab::Subtasks,
                "detail-tab-subtasks",
                "Sub-tasks",
                (sub_total > 0).then(|| format!("{sub_done}/{sub_total}")),
                cx,
            ))
            .when(is_team_task, |d| {
                d.child(tab_btn(
                    DetailTab::Thread,
                    "detail-tab-thread",
                    "Thread",
                    (team_comments > 0).then(|| team_comments.to_string()),
                    cx,
                ))
            })
            .child(tab_btn(
                DetailTab::Attachments,
                "detail-tab-attachments",
                "Files",
                (total_att_count > 0).then(|| total_att_count.to_string()),
                cx,
            ))
            .child(tab_btn(
                DetailTab::Proof,
                "detail-tab-proof",
                "Proof",
                (confirmed_proofs > 0).then(|| confirmed_proofs.to_string()),
                cx,
            ));

        let accent = t.accent;
        let tab_body: AnyElement = match active_tab {
            DetailTab::Subtasks => div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .pt(px(4.))
                        .child(
                            div()
                                .text_xs()
                                .text_color(t.text_muted)
                                .child(if sub_total == 0 {
                                    "Break this task into smaller steps".to_string()
                                } else {
                                    format!("{sub_done} of {sub_total} completed")
                                }),
                        )
                        .child(
                            div()
                                .id("panel-add-sub")
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .px(px(8.))
                                .py(px(3.))
                                .rounded(px(6.))
                                .cursor_pointer()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(t.accent)
                                .hover(|s| s.bg(t.element_hover))
                                .child(icon("plus", px(12.), t.accent))
                                .child("Add sub-task")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let Some(item) = this.store.item(id).cloned() else {
                                        return;
                                    };
                                    this.open_modal(
                                        Modal::QuickAdd {
                                            project: item.project_id,
                                            section: item.section_id,
                                            parent: Some(id),
                                        },
                                        window,
                                        cx,
                                    )
                                })),
                        ),
                )
                .child(if subtask_rows.is_empty() {
                    self.panel_box(cx)
                        .child(empty_note("No sub-tasks yet."))
                        .into_any_element()
                } else {
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .children(subtask_rows)
                        .into_any_element()
                })
                .into_any_element(),
            DetailTab::Thread => team_section
                .unwrap_or_else(|| {
                    self.panel_box(cx)
                        .child(empty_note("Encrypted team threads appear on shared projects."))
                        .into_any_element()
                }),
            DetailTab::Attachments => div()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .pt(px(4.))
                        .child(
                            div()
                                .text_xs()
                                .text_color(t.text_muted)
                                .child("Drop files here or attach from disk"),
                        )
                        .child(
                            div()
                                .id("panel-add-attachment")
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .px(px(8.))
                                .py(px(3.))
                                .rounded(px(6.))
                                .cursor_pointer()
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(t.accent)
                                .hover(|s| s.bg(t.element_hover))
                                .child(icon("plus", px(12.), t.accent))
                                .child("Attach")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.attach_files(id, cx)
                                })),
                        ),
                )
                .child(
                    self.panel_box(cx)
                        .id("attachments-box")
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .when(
                            attachment_rows.is_empty() && team_attachment_rows.is_empty(),
                            |d| d.child(empty_note("No attachments yet. Drop files here.")),
                        )
                        .children(attachment_rows)
                        .children(team_attachment_rows)
                        .drag_over::<gpui::ExternalPaths>(move |s, _, _, _| {
                            s.border_color(accent)
                        })
                        .on_drop(cx.listener(
                            move |this, paths: &gpui::ExternalPaths, _, cx| {
                                cx.stop_propagation();
                                for path in paths.paths() {
                                    if let Err(err) =
                                        this.store.add_attachment(id, &path.to_string_lossy())
                                    {
                                        this.show_error(err, cx);
                                    }
                                }
                                cx.notify();
                            },
                        )),
                )
                .into_any_element(),
            DetailTab::Proof => self.render_proof_tab(id, &notarizations, cx),
        };

        div()
            .id("detail-panel")
            .occlude()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w(px(PANEL_WIDTH))
            .h_full()
            .bg(t.panel)
            .border_l_1()
            .border_color(t.border)
            .shadow_lg()
            .child(top)
            .child(
                div()
                    .id("detail-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .px(px(16.))
                    .pb(px(24.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(self.panel_heading("Title", None, cx))
                    .child(
                        self.panel_box(cx)
                            .px(px(2.))
                            .py(px(8.))
                            .min_h(px(64.))
                            .text_base()
                            .child(Input::new(&self.title_input).appearance(false)),
                    )
                    .child(self.panel_heading("Properties", None, cx))
                    .child(properties)
                    .child(
                        self.panel_heading(
                            "Description",
                            Some(
                                ui::icon_button("panel-expand", "maximize-2", cx)
                                    .tooltip(|w, cx| crate::sidebar::tooltip("Expand", w, cx))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_modal(Modal::Description(id), window, cx)
                                    }))
                                    .into_any_element(),
                            ),
                            cx,
                        ),
                    )
                    .child(
                        // Grows to about five lines, then crops; expand to read
                        // or edit the rest.
                        self.panel_box(cx)
                            .flex_shrink_0()
                            .px(px(2.))
                            .py(px(8.))
                            .min_h(px(72.))
                            .max_h(px(136.))
                            .overflow_hidden()
                            .text_base()
                            .child(description),
                    )
                    .child(tabs_bar)
                    .child(tab_body)
                    .when_some(project, |d, p| {
                        d.child(div().pt(px(12.)).text_xs().text_color(t.text_muted).child(
                            format!(
                                "In {} · added {}",
                                p.name,
                                item.added_at.get(..10).unwrap_or("")
                            ),
                        ))
                    }),
            )
            .into_any_element()
    }

    /// Plain-language Midnight proof tab inside Task Details (`Taskk` + `Waypoint`).
    fn render_proof_tab(
        &self,
        id: Id,
        notarizations: &[crate::store::Notarization],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = theme(cx).clone();
        let enabled = cx.global::<Settings>().notarize.enabled;
        let confirmed: Vec<_> = notarizations
            .iter()
            .filter(|n| n.status == NotarizationStatus::Confirmed)
            .collect();
        let pending = notarizations.iter().any(|n| {
            self.notarize.busy.contains(&n.id)
                || matches!(
                    n.status,
                    NotarizationStatus::Pending | NotarizationStatus::Submitted
                )
        });
        let changed = confirmed
            .last()
            .is_some_and(|n| notary::changed_since(&self.store, n) == Some(true));
        let summary = if pending {
            "Sealing on Midnight — waiting for block confirmation.".to_string()
        } else if let Some(last) = confirmed.last() {
            let when = last
                .block_time_ms
                .map(local_block_time)
                .unwrap_or_else(|| last.created_at.get(..10).unwrap_or("").to_string());
            if changed {
                format!("Edited after seal ({when}) — original proof still verifies.")
            } else {
                format!("Sealed on Midnight ({when}) — matches current task state.")
            }
        } else if enabled {
            "Not notarized yet. Freeze a timestamped .metis-proof.json receipt on Midnight."
                .to_string()
        } else {
            "Midnight Notarize is off. Turn it on in Preferences → Accounts → Midnight."
                .to_string()
        };

        let receipt_rows: Vec<AnyElement> = confirmed
            .iter()
            .rev()
            .map(|n| {
                let nid = n.id;
                let when = n
                    .block_time_ms
                    .map(local_block_time)
                    .unwrap_or_else(|| n.created_at.get(..10).unwrap_or("").to_string());
                let block = n
                    .block_height
                    .map(|h| format!("Block #{h}"))
                    .unwrap_or_else(|| "Confirmed".into());
                div()
                    .id(SharedString::from(format!("proof-receipt-{nid}")))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .bg(t.background.opacity(0.5))
                    .border_1()
                    .border_color(t.border_variant)
                    .child(icon("stamp", px(14.), crate::theme::notarized_color()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_xs().font_weight(FontWeight::MEDIUM).child(block))
                            .child(div().text_xs().text_color(t.text_muted).child(when)),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("proof-export-{nid}")))
                            .px(px(8.))
                            .py(px(3.))
                            .rounded(px(5.))
                            .cursor_pointer()
                            .bg(t.element_hover)
                            .hover(|s| s.bg(t.element_active))
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .child("Export Proof")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.notarize_export(nid, cx)
                            })),
                    )
                    .into_any_element()
            })
            .collect();

        self.panel_box(cx)
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .child(icon(
                        if changed {
                            "triangle-alert"
                        } else if !confirmed.is_empty() {
                            "shield-check"
                        } else {
                            "stamp"
                        },
                        px(16.),
                        if changed {
                            t.danger
                        } else if !confirmed.is_empty() {
                            crate::theme::notarized_color()
                        } else {
                            t.text_muted
                        },
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .whitespace_normal()
                            .text_xs()
                            .text_color(if changed { t.danger } else { t.text })
                            .child(summary),
                    ),
            )
            .children(receipt_rows)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.))
                    .pt(px(2.))
                    .child(
                        div()
                            .id("proof-all-notarizations")
                            .text_xs()
                            .text_color(t.text_muted)
                            .cursor_pointer()
                            .hover(|s| s.text_color(t.text))
                            .child("Notarize Settings")
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_modal(Modal::Preferences(PrefPage::Midnight), window, cx)
                            })),
                    )
                    .when(enabled, |d| {
                        d.child(
                            div()
                                .id("proof-notarize-now")
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .px(px(10.))
                                .py(px(5.))
                                .rounded(px(6.))
                                .cursor_pointer()
                                .bg(t.accent)
                                .text_color(t.on_accent)
                                .text_xs()
                                .font_weight(FontWeight::MEDIUM)
                                .hover(|s| s.opacity(0.9))
                                .child(icon("stamp", px(12.), t.on_accent))
                                .child(if confirmed.is_empty() {
                                    "Notarize Task"
                                } else {
                                    "Seal New Snapshot"
                                })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.open_modal(
                                        Modal::Notarize(notary::Target::Task(id)),
                                        window,
                                        cx,
                                    )
                                })),
                        )
                    }),
            )
            .into_any_element()
    }

    /// Waypoint-inspired Two-State Right Inspector when no task is selected:
    /// **Project & Trust Overview** (completion %, Needs Attention list,
    /// Notarize seal status + 1-click Notarize, Team policy & proposals).
    pub fn render_project_overview(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = theme(cx).clone();
        let settings = cx.global::<Settings>().clone();
        let today = today();
        let project_id = match self.view {
            View::Project(id) => Some(id),
            View::Filter(ref v) if v == "inbox" => Some(self.store.inbox_id()),
            _ => None,
        };
        let (title, _, _, _) = self.view_title_and_icon();
        let scope_items: Vec<Item> = match project_id {
            Some(pid) => self
                .store
                .items
                .iter()
                .filter(|i| i.project_id == pid)
                .cloned()
                .collect(),
            None => self.store.items.clone(),
        };
        let total = scope_items.len();
        let completed = scope_items.iter().filter(|i| i.checked).count();
        let open = total.saturating_sub(completed);
        let pct = if total > 0 {
            ((completed as f32 / total as f32) * 100.0).round() as usize
        } else {
            0
        };
        let filled_dots = if total > 0 {
            ((completed as f32 / total as f32) * 14.0).round() as usize
        } else {
            0
        };

        // Needs Attention: overdue tasks + blocked team tasks.
        let mut attention: Vec<(Id, String, String)> = Vec::new();
        for item in scope_items.iter().filter(|i| !i.checked) {
            if let Some(due) = item.due
                && due < today
            {
                let days = (today - due).num_days();
                attention.push((
                    item.id,
                    item.content.clone(),
                    format!("Overdue by {days} day{}", if days == 1 { "" } else { "s" }),
                ));
            }
        }
        let team_overview = project_id.and_then(|pid| self.team_project_overview(pid));
        if let Some(ref ov) = team_overview {
            for (item_id, name, reason) in &ov.blocked_items {
                if !attention.iter().any(|(id, _, _)| id == item_id) {
                    let why = match reason {
                        Some(r) if !r.is_empty() => format!("Blocked: {r}"),
                        _ => "Blocked — waiting on team".to_string(),
                    };
                    attention.push((*item_id, name.clone(), why));
                }
            }
        }
        attention.truncate(5);

        // Project Notarize seal status.
        let project_notarizations: Vec<_> = project_id
            .map(|pid| {
                self.store
                    .notarizations_of_project(pid)
                    .into_iter()
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        let last_confirmed = project_notarizations
            .iter()
            .rev()
            .find(|n| n.status == NotarizationStatus::Confirmed);
        let changed_after_seal = last_confirmed
            .is_some_and(|n| notary::changed_since(&self.store, n) == Some(true));
        let seal_text = if let Some(n) = last_confirmed {
            let when = n
                .block_time_ms
                .map(local_block_time)
                .unwrap_or_else(|| n.created_at.get(..10).unwrap_or("").to_string());
            if changed_after_seal {
                format!("Edited since seal ({when}) — original proof still verifies.")
            } else {
                format!("Sealed on Midnight ({when}) — project snapshot verified.")
            }
        } else if settings.notarize.enabled {
            "Not sealed yet. Record a private Midnight proof for this project's tasks.".to_string()
        } else {
            "Turn on Notarize in Preferences → Midnight to seal timestamped proofs.".to_string()
        };

        let top = div()
            .flex()
            .items_center()
            .justify_between()
            .h(px(44.))
            .px(px(14.))
            .border_b_1()
            .border_color(t.border_variant)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(icon("shield-check", px(15.), t.accent))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .child("Project & Trust Overview"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .when(
                        settings.always_show_details_sidebar && !crate::title_bar::visible(&settings),
                        |d| d.children(self.window_controls(window, cx)),
                    )
                    .when(!settings.always_show_details_sidebar, |d| {
                        d.child(
                            ui::icon_button("overview-close", "x", cx)
                                .tooltip(|w, cx| crate::sidebar::tooltip("Close Inspector", w, cx))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.inspector_open = false;
                                    cx.notify();
                                })),
                        )
                    }),
            );

        div()
            .id("overview-panel")
            .occlude()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w(px(PANEL_WIDTH))
            .h_full()
            .bg(t.panel)
            .border_l_1()
            .border_color(t.border)
            .shadow_lg()
            .child(top)
            .child(
                div()
                    .id("overview-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .px(px(16.))
                    .py(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    // 1. Completion & dot-matrix progress card
                    .child(
                        self.panel_box(cx)
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(t.text_muted)
                                            .child(title.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_lg()
                                            .font_weight(FontWeight::BOLD)
                                            .child(format!("{pct}%")),
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(4.))
                                    .children((0..14).map(|i| {
                                        div()
                                            .size(px(8.))
                                            .rounded_full()
                                            .bg(if i < filled_dots {
                                                t.accent
                                            } else {
                                                t.border_variant
                                            })
                                    })),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(t.text_muted)
                                    .child(format!("{completed} completed · {open} open")),
                            ),
                    )
                    // 2. Needs Attention callouts
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(t.text)
                                            .child("Needs Attention"),
                                    )
                                    .when(!attention.is_empty(), |d| {
                                        d.child(
                                            div()
                                                .text_xs()
                                                .text_color(t.danger)
                                                .child(format!("{} at risk", attention.len())),
                                        )
                                    }),
                            )
                            .child(if attention.is_empty() {
                                self.panel_box(cx)
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .child(icon("circle-check", px(15.), t.accent))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(t.text_muted)
                                            .child("Everything is on track — nothing overdue or blocked."),
                                    )
                                    .into_any_element()
                            } else {
                                self.panel_box(cx)
                                    .p(px(6.))
                                    .flex()
                                    .flex_col()
                                    .gap(px(4.))
                                    .children(attention.into_iter().map(|(tid, label, reason)| {
                                        div()
                                            .id(SharedString::from(format!("attn-{tid}")))
                                            .flex()
                                            .items_start()
                                            .gap(px(8.))
                                            .px(px(8.))
                                            .py(px(6.))
                                            .rounded(px(6.))
                                            .cursor_pointer()
                                            .hover(|s| s.bg(t.element_hover))
                                            .child(
                                                div()
                                                    .pt(px(2.))
                                                    .child(icon("triangle-alert", px(13.), t.danger)),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .truncate()
                                                            .child(label),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_xs()
                                                            .text_color(t.danger)
                                                            .child(reason),
                                                    ),
                                            )
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.open_details(tid, window, cx)
                                            }))
                                    }))
                                    .into_any_element()
                            }),
                    )
                    // 3. Notarize Seal Status + 1-click CTA
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(t.text)
                                    .child("Midnight Seal"),
                            )
                            .child(
                                self.panel_box(cx)
                                    .flex()
                                    .flex_col()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .flex()
                                            .items_start()
                                            .gap(px(8.))
                                            .child(icon(
                                                "stamp",
                                                px(15.),
                                                if changed_after_seal {
                                                    t.danger
                                                } else if last_confirmed.is_some() {
                                                    crate::theme::notarized_color()
                                                } else {
                                                    t.text_muted
                                                },
                                            ))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .whitespace_normal()
                                                    .text_xs()
                                                    .text_color(t.text_muted)
                                                    .child(seal_text),
                                            ),
                                    )
                                    .when_some(project_id, |d, pid| {
                                        d.child(
                                            div()
                                                .id("overview-notarize-project")
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .gap(px(6.))
                                                .h(px(30.))
                                                .rounded(px(6.))
                                                .cursor_pointer()
                                                .bg(t.accent)
                                                .text_color(t.on_accent)
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .hover(|s| s.opacity(0.9))
                                                .child(icon("stamp", px(13.), t.on_accent))
                                                .child(if settings.notarize.enabled {
                                                    "Notarize Project"
                                                } else {
                                                    "Set Up Notarize…"
                                                })
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    if cx.global::<Settings>().notarize.enabled {
                                                        this.open_modal(
                                                            Modal::Notarize(
                                                                notary::Target::Project(pid),
                                                            ),
                                                            window,
                                                            cx,
                                                        );
                                                    } else {
                                                        this.open_modal(
                                                            Modal::Preferences(PrefPage::Midnight),
                                                            window,
                                                            cx,
                                                        );
                                                    }
                                                })),
                                        )
                                    }),
                            ),
                    )
                    // 4. Team Policy & Governance Summary (for Team projects)
                    .when_some(team_overview, |d, ov| {
                        let team_id = ov.team_id;
                        let mode = if ov.anonymous {
                            "Anonymous tree"
                        } else if ov.on_chain {
                            "On-chain policy"
                        } else {
                            "Encrypted roster"
                        };
                        let mut alerts: Vec<String> = Vec::new();
                        if ov.pending_proposals > 0 {
                            alerts.push(format!(
                                "{} policy proposal{} waiting on unanimous lead approval",
                                ov.pending_proposals,
                                if ov.pending_proposals == 1 { "" } else { "s" }
                            ));
                        }
                        if ov.join_requests > 0 {
                            alerts.push(format!(
                                "{} member{} waiting to join this team",
                                ov.join_requests,
                                if ov.join_requests == 1 { "" } else { "s" }
                            ));
                        }
                        if ov.on_chain && ov.unanchored_count > 0 {
                            alerts.push(format!(
                                "{} event{} pending Midnight anchor",
                                ov.unanchored_count,
                                if ov.unanchored_count == 1 { "" } else { "s" }
                            ));
                        }
                        if let Some(err) = ov.sync_error {
                            alerts.push(format!("Relay sync paused: {err}"));
                        }
                        d.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .text_xs()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(t.text)
                                        .child("Team Governance"),
                                )
                                .child(
                                    self.panel_box(cx)
                                        .flex()
                                        .flex_col()
                                        .gap(px(8.))
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .font_weight(FontWeight::BOLD)
                                                        .child(format!(
                                                            "{} · Policy v{}",
                                                            ov.team_name, ov.epoch
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(t.text_muted)
                                                        .child(mode),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(t.text_muted)
                                                .child(format!(
                                                    "{} lead{} · {} member{} · {} anchored",
                                                    ov.leads,
                                                    if ov.leads == 1 { "" } else { "s" },
                                                    ov.members,
                                                    if ov.members == 1 { "" } else { "s" },
                                                    ov.anchored_count,
                                                )),
                                        )
                                        .children(alerts.into_iter().map(|msg| {
                                            div()
                                                .px(px(8.))
                                                .py(px(5.))
                                                .rounded(px(6.))
                                                .bg(t.element_hover)
                                                .text_xs()
                                                .text_color(t.text)
                                                .child(msg)
                                        }))
                                        .child(
                                            div()
                                                .id("overview-team-settings")
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .gap(px(6.))
                                                .h(px(28.))
                                                .rounded(px(6.))
                                                .cursor_pointer()
                                                .bg(t.element_hover)
                                                .hover(|s| s.bg(t.element_active))
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .child(icon("users", px(13.), t.text))
                                                .child("Open Team Settings")
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.open_modal(
                                                        Modal::TeamSettings(team_id),
                                                        window,
                                                        cx,
                                                    )
                                                })),
                                        ),
                                ),
                        )
                    })
                    .child(
                        div()
                            .pt(px(4.))
                            .text_xs()
                            .text_color(t.text_muted)
                            .child("Click any task to inspect details, sub-tasks, thread, or proof."),
                    ),
            )
            .into_any_element()
    }
}
