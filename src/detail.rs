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
use crate::settings::{ClockFormat, Settings};
use crate::store::{Id, Item, today};
use crate::ui::{self, MenuItem, icon, theme};
use crate::workspace::{Modal, Workspace};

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
            return div().into_any_element();
        };
        if self.editing != Some(item.id) {
            self.begin_edit(item.id, window, cx);
        }
        let id = item.id;

        // ----- top bar: pin · ⋮ · close
        let top = div()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(2.))
            .h(px(44.))
            .px(px(8.))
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
                        .on_click(
                            cx.listener(|this, _, window, cx| this.close_details(window, cx)),
                        ),
                )
            });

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
        let empty_note = |text: &'static str| {
            div()
                .flex()
                .justify_center()
                .py(px(10.))
                .text_sm()
                .text_color(t.text)
                .child(text)
        };

        let accent = t.accent;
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
                    .when_some(team_section, |d, section| {
                        d.child(self.panel_heading("Team", None, cx)).child(section)
                    })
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
                    .child(
                        self.panel_heading(
                            "Sub-tasks",
                            Some(
                                ui::icon_button("panel-add-sub", "plus", cx)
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
                                    }))
                                    .into_any_element(),
                            ),
                            cx,
                        ),
                    )
                    .child(if subtask_rows.is_empty() {
                        self.panel_box(cx)
                            .child(empty_note("No subtasks added yet. Get started!"))
                            .into_any_element()
                    } else {
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .children(subtask_rows)
                            .into_any_element()
                    })
                    .child(
                        self.panel_heading(
                            "Attachments",
                            Some(
                                ui::icon_button("panel-add-attachment", "plus", cx)
                                    .on_click(
                                        cx.listener(move |this, _, _, cx| {
                                            this.attach_files(id, cx)
                                        }),
                                    )
                                    .into_any_element(),
                            ),
                            cx,
                        ),
                    )
                    .child(
                        self.panel_box(cx)
                            .id("attachments-box")
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .when(attachment_rows.is_empty(), |d| {
                                d.child(empty_note("No attachments found. Add files here."))
                            })
                            .children(attachment_rows)
                            // Drop files from the file manager to attach them.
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
                    .when_some(self.render_item_git_section(id, cx), |d, sec| d.child(sec))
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
}
