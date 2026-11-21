//! Preferences dialog.

use gpui::{AnyElement, Context, FontWeight, Hsla, SharedString, Window, div, prelude::*, px};

use crate::settings::{
    ALL_VIEWS, AUTO_REMINDER_CHOICES, ClockFormat, CompleteTask, NewTaskPosition, ProjectsSortBy,
    Settings, SortDirection, StartOfWeek, view_icon, view_title,
};
use crate::store::{Id, Store};
use crate::theme::{
    ACCENTS, Appearance, StyleSet, accent_hex, filter_color, filter_color_for, item_color,
};
use crate::ui::{self, MenuItem, combo_value, group, icon, pref_row, stepper, switch, theme};
use crate::workspace::{Anchors, Modal, PrefPage, Workspace, track_anchor_in};
use gpui_component::Disableable as _;
use gpui_component::Sizable as _;
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::Input;

type W = Workspace;

/// A switch row bound to a boolean setting.
fn switch_row(
    id: &'static str,
    title: &'static str,
    subtitle: Option<&'static str>,
    get: fn(&Settings) -> bool,
    set: fn(&mut Settings, bool),
    cx: &mut Context<W>,
) -> AnyElement {
    let on = get(cx.global::<Settings>());
    pref_row(
        id,
        title,
        subtitle,
        switch(SharedString::from(format!("{id}-switch")), on, cx),
        cx,
    )
    .cursor_pointer()
    .on_click(cx.listener(move |this, _, window, cx| {
        this.update_settings(window, cx, |s| set(s, !on));
        if id == "run-on-startup"
            && let Err(err) = Workspace::apply_autostart(!on)
        {
            this.show_error(err, cx);
        }
    }))
    .into_any_element()
}

impl Workspace {
    /// A combo row: shows the current choice, opens a menu of all choices right
    /// under it (the same place wherever the row is clicked).
    #[allow(clippy::too_many_arguments)]
    fn combo_row(
        &self,
        id: &'static str,
        title: &'static str,
        subtitle: Option<&'static str>,
        choices: Vec<&'static str>,
        selected: usize,
        set: fn(&mut Settings, usize),
        cx: &mut Context<W>,
    ) -> AnyElement {
        let value = choices.get(selected).copied().unwrap_or("");
        pref_row(
            id,
            title,
            subtitle,
            anchored_combo(&self.anchors, id, value, cx),
            cx,
        )
        .cursor_pointer()
        .on_click(cx.listener(move |this, _, window, cx| {
            let items = choices
                .iter()
                .enumerate()
                .map(|(ix, label)| {
                    MenuItem::entry(*label, move |this, window, cx| {
                        this.update_settings(window, cx, |s| set(s, ix))
                    })
                    .checked(ix == selected)
                })
                .collect();
            this.open_menu_below(id, true, items, window, cx);
        }))
        .into_any_element()
    }
}

/// The current choice of a combo row, tracked as `key` so its menu opens
/// right-aligned under it.
pub fn anchored_combo(
    anchors: &Anchors,
    key: &'static str,
    value: impl Into<SharedString>,
    cx: &gpui::App,
) -> gpui::Div {
    div()
        .relative()
        .child(combo_value(value, cx))
        .child(track_anchor_in(anchors, key))
}

fn nav_row(
    id: &'static str,
    icon_name: &'static str,
    title: &'static str,
    subtitle: Option<String>,
    page: PrefPage,
    cx: &mut Context<W>,
) -> AnyElement {
    let t = theme(cx).clone();
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(12.))
        .min_h(px(52.))
        .px(px(12.))
        .cursor_pointer()
        .hover(|s| s.bg(t.element_hover))
        .child(icon(icon_name, px(16.), t.text))
        .child(ui::row_text(title, subtitle.map(SharedString::from), cx))
        .child(icon("chevron-right", px(16.), t.text_muted))
        .on_click(cx.listener(move |this, _, window, cx| {
            if page == PrefPage::Midnight {
                // Loads the page's inputs and refreshes its status.
                this.open_modal(Modal::Preferences(page), window, cx);
                return;
            }
            this.modal = Some(Modal::Preferences(page));
            cx.notify();
        }))
        .into_any_element()
}

impl Workspace {
    pub fn render_preferences(
        &mut self,
        page: PrefPage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = theme(cx).clone();
        let body: Vec<AnyElement> = match page {
            PrefPage::Main => self.prefs_main(cx),
            PrefPage::Accounts => self.prefs_accounts(cx),
            PrefPage::HomeView => self.prefs_home_view(cx),
            PrefPage::General => self.prefs_general(cx),
            PrefPage::TaskSettings => self.prefs_tasks(cx),
            PrefPage::Sidebar => self.prefs_sidebar(cx),
            PrefPage::Appearance => self.prefs_appearance(cx),
            PrefPage::CalendarEvents => self.prefs_calendar(cx),
            PrefPage::QuickAdd => self.prefs_quick_add(cx),
            PrefPage::Backups => self.prefs_backups(cx),
            PrefPage::Midnight => self.prefs_midnight(cx),
            PrefPage::Teams => self.prefs_teams(cx),
        };
        let _ = window;
        div()
            .id("preferences")
            .occlude()
            .w(px(480.))
            .h(px(640.))
            .max_h_full()
            .flex()
            .flex_col()
            .rounded(px(12.))
            .bg(t.background)
            .border_1()
            .border_color(t.border)
            .shadow_lg()
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(48.))
                    .px(px(10.))
                    .flex_shrink_0()
                    .child(div().w(px(28.)).when(page != PrefPage::Main, |d| {
                        d.child(ui::icon_button("prefs-back", "chevron-left", cx).on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.modal = Some(Modal::Preferences(page.parent()));
                                cx.notify();
                            }),
                        ))
                    }))
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .justify_center()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .child(page.title()),
                    )
                    .child(
                        ui::icon_button("prefs-close", "x", cx).on_click(
                            cx.listener(|this, _, window, cx| this.close_modal(window, cx)),
                        ),
                    ),
            )
            .child(
                div()
                    .id("prefs-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .px(px(16.))
                    .pb(px(20.))
                    .flex()
                    .flex_col()
                    .gap(px(18.))
                    .children(body),
            )
            .into_any_element()
    }

    fn prefs_main(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let s = cx.global::<Settings>().clone();
        let appearance = format!(
            "{} · {}",
            s.style_set.label(),
            if s.system_appearance {
                "System"
            } else {
                s.appearance.short()
            }
        );
        vec![
            group(
                None,
                vec![nav_row(
                    "p-accounts",
                    "cloud",
                    "Accounts",
                    Some("Teams, Midnight Notarize, sync providers".into()),
                    PrefPage::Accounts,
                    cx,
                )],
                cx,
            )
            .into_any_element(),
            group(
                None,
                vec![
                    nav_row(
                        "p-home",
                        "house",
                        "Home View",
                        Some("Set the view shown at first launch".into()),
                        PrefPage::HomeView,
                        cx,
                    ),
                    nav_row(
                        "p-general",
                        "settings",
                        "General",
                        Some("Customize to your liking".into()),
                        PrefPage::General,
                        cx,
                    ),
                    nav_row(
                        "p-tasks",
                        "circle-check",
                        "Task Settings",
                        None,
                        PrefPage::TaskSettings,
                        cx,
                    ),
                    nav_row(
                        "p-sidebar",
                        "panel-left",
                        "Sidebar",
                        Some("Customize your sidebar".into()),
                        PrefPage::Sidebar,
                        cx,
                    ),
                    nav_row(
                        "p-appearance",
                        "palette",
                        "Appearance",
                        Some(appearance),
                        PrefPage::Appearance,
                        cx,
                    ),
                    nav_row(
                        "p-calendar",
                        "calendar",
                        "Calendar Events",
                        Some("Manage which calendars are shown".into()),
                        PrefPage::CalendarEvents,
                        cx,
                    ),
                    nav_row(
                        "p-quickadd",
                        "square-plus",
                        "Quick Add",
                        Some("Adding to-do's from anywhere".into()),
                        PrefPage::QuickAdd,
                        cx,
                    ),
                    nav_row(
                        "p-backups",
                        "hard-drive-download",
                        "Backups",
                        Some("Backup, restore, import from another app".into()),
                        PrefPage::Backups,
                        cx,
                    ),
                ],
                cx,
            )
            .into_any_element(),
        ]
    }

    fn prefs_accounts(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = theme(cx).clone();
        let row = |id: &'static str, name: &'static str, cx: &mut Context<Self>| {
            pref_row(
                id,
                name,
                Some("Not available yet — Metis is local-only"),
                div().text_xs().text_color(t.text_placeholder).child("Soon"),
                cx,
            )
            .opacity(0.6)
            .into_any_element()
        };
        let notarize = cx.global::<Settings>().notarize.enabled;
        let teams = self.store.teams().map(|t| t.len()).unwrap_or(0);
        let team_subtitle = match (&self.teams.identity, teams) {
            (None, _) => "Share projects with people you choose".to_string(),
            (Some(_), 0) => "Identity set up · no teams yet".to_string(),
            (Some(_), 1) => "1 team".to_string(),
            (Some(_), n) => format!("{n} teams"),
        };
        vec![
            group(
                Some("Teams"),
                vec![nav_row("acc-teams", "users", "Teams", Some(team_subtitle), PrefPage::Teams, cx)],
                cx,
            )
            .into_any_element(),
            group(
                Some("Notarize"),
                vec![nav_row(
                    "acc-midnight",
                    "stamp",
                    "Midnight",
                    Some(if notarize {
                        "On · prove a task existed, without publishing it".into()
                    } else {
                        "Off · prove a task existed, without publishing it".into()
                    }),
                    PrefPage::Midnight,
                    cx,
                )],
                cx,
            )
            .into_any_element(),
            group(Some("Accounts"), vec![row("acc-todoist", "Todoist", cx), row("acc-nextcloud", "Nextcloud", cx), row("acc-caldav", "CalDAV", cx)], cx)
                .into_any_element(),
            div()
                .px(px(4.))
                .text_xs()
                .text_color(t.text_muted)
                .child("Your tasks are stored on this computer. Team projects share their tasks, end-to-end encrypted, only with the people you accept. Sync providers will plug into the same data model later. Notarize, when on, publishes only fingerprints.")
                .into_any_element(),
        ]
    }

    fn prefs_home_view(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let current = cx.global::<Settings>().home_view.clone();
        let mut filters = Vec::new();
        for view in ALL_VIEWS.iter().filter(|v| **v != "labels") {
            let key = view.to_string();
            let selected = current == key;
            filters.push(
                pref_row(
                    SharedString::from(format!("home-{view}")),
                    view_title(view),
                    None,
                    ui::radio(selected, cx),
                    cx,
                )
                .cursor_pointer()
                .child(div())
                .on_click(cx.listener(move |this, _, window, cx| {
                    let key = key.clone();
                    this.update_settings(window, cx, move |s| s.home_view = key)
                }))
                .into_any_element(),
            );
        }
        let mut projects = Vec::new();
        for p in self.ordered_projects(cx) {
            let key = format!("project:{}", p.id);
            let selected = current == key;
            projects.push(
                pref_row(
                    SharedString::from(format!("home-p{}", p.id)),
                    p.name.clone(),
                    None,
                    ui::radio(selected, cx),
                    cx,
                )
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| {
                    let key = key.clone();
                    this.update_settings(window, cx, move |s| s.home_view = key)
                }))
                .into_any_element(),
            );
        }
        let mut out = vec![group(Some("Filters"), filters, cx).into_any_element()];
        if !projects.is_empty() {
            out.push(group(Some("Projects"), projects, cx).into_any_element());
        }
        out
    }

    fn prefs_general(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let s = cx.global::<Settings>().clone();
        vec![
            group(
                Some("Projects"),
                vec![
                    self.combo_row(
                        "sort-projects",
                        "Sort by",
                        None,
                        vec!["Custom Sort Order", "Alphabetically"],
                        (s.projects_sort_by == ProjectsSortBy::Alphabetically) as usize,
                        |s, ix| s.projects_sort_by = if ix == 0 { ProjectsSortBy::Custom } else { ProjectsSortBy::Alphabetically },
                        cx,
                    ),
                    self.combo_row(
                        "order-projects",
                        "Ordered",
                        None,
                        vec!["Ascending", "Descending"],
                        (s.projects_ordered == SortDirection::Descending) as usize,
                        |s, ix| s.projects_ordered = if ix == 0 { SortDirection::Ascending } else { SortDirection::Descending },
                        cx,
                    ),
                ],
                cx,
            )
            .into_any_element(),
            group(
                Some("DE Integration"),
                vec![
                    switch_row("run-on-startup", "Run on Startup", Some("Launch Metis automatically when you start your computer"), |s| s.run_on_startup, |s, v| s.run_on_startup = v, cx),
                    switch_row("run-in-background", "Run in Background", Some("Keep Metis running in the system tray when closing the window"), |s| s.run_in_background, |s, v| s.run_in_background = v, cx),
                ],
                cx,
            )
            .into_any_element(),
            group(
                Some("Date and Time"),
                vec![
                    self.combo_row(
                        "clock-format",
                        "Clock Format",
                        None,
                        vec!["24h", "12h"],
                        (s.clock_format == ClockFormat::H12) as usize,
                        |s, ix| s.clock_format = if ix == 0 { ClockFormat::H24 } else { ClockFormat::H12 },
                        cx,
                    ),
                    self.combo_row(
                        "start-week",
                        "Start of the Week",
                        None,
                        vec!["Sunday", "Monday"],
                        (s.start_week == StartOfWeek::Monday) as usize,
                        |s, ix| s.start_week = if ix == 0 { StartOfWeek::Sunday } else { StartOfWeek::Monday },
                        cx,
                    ),
                    switch_row("smart-dates", "Smart Date Recognition", Some("Detect dates, priorities, #projects and @labels while typing in Quick Add"), |s| s.smart_date_recognition, |s, v| s.smart_date_recognition = v, cx),
                ],
                cx,
            )
            .into_any_element(),
        ]
    }

    fn prefs_tasks(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let s = cx.global::<Settings>().clone();
        vec![
            group(
                Some("General"),
                vec![
                    self.combo_row(
                        "complete-task",
                        "Task Completion",
                        Some("Choose how tasks behave when marked as complete"),
                        vec!["Complete Instantly", "Complete with Undo"],
                        (s.complete_task == CompleteTask::WithUndo) as usize,
                        |s, ix| s.complete_task = if ix == 0 { CompleteTask::Instantly } else { CompleteTask::WithUndo },
                        cx,
                    ),
                    self.combo_row(
                        "default-priority",
                        "Default Priority",
                        None,
                        vec!["Priority 1", "Priority 2", "Priority 3", "None"],
                        (s.default_priority.clamp(1, 4) - 1) as usize,
                        |s, ix| s.default_priority = ix as u8 + 1,
                        cx,
                    ),
                    switch_row("cross-out", "Cross Out Completed Tasks", None, |s| s.underline_completed_tasks, |s, v| s.underline_completed_tasks = v, cx),
                    self.combo_row(
                        "new-task-position",
                        "New Task Position",
                        None,
                        vec!["Start", "End"],
                        (s.new_tasks_position == NewTaskPosition::End) as usize,
                        |s, ix| s.new_tasks_position = if ix == 0 { NewTaskPosition::Start } else { NewTaskPosition::End },
                        cx,
                    ),
                    switch_row("show-completed-subtasks", "Always Show Completed Sub-Tasks", Some("Keep all completed subtasks visible without collapsing them"), |s| s.always_show_completed_subtasks, |s, v| s.always_show_completed_subtasks = v, cx),
                    switch_row("complete-tone", "Task Complete Tone", Some("Play a sound when tasks are completed"), |s| s.task_complete_tone, |s, v| s.task_complete_tone = v, cx),
                    switch_row("open-sidebar", "Open Tasks in Sidebar View", Some("Always display task details in the sidebar instead of expanding in list view."), |s| s.open_task_sidebar, |s, v| s.open_task_sidebar = v, cx),
                    switch_row("focus-mode", "Single Task Focus Mode", Some("Allow only one task to be expanded at a time in list view"), |s| s.attention_at_one, |s, v| s.attention_at_one = v, cx),
                    switch_row("markdown", "Enable Markdown Formatting", Some("Toggle Markdown support for tasks on or off"), |s| s.enable_markdown_formatting, |s, v| s.enable_markdown_formatting = v, cx),
                    switch_row("details-sidebar", "Always Show Details Sidebar", Some("Keep the details sidebar always visible for faster task navigation, without repeatedly opening and closing it"), |s| s.always_show_details_sidebar, |s, v| s.always_show_details_sidebar = v, cx),
                    switch_row("spell-check", "Enable Spell Checking", Some("Check spelling in task descriptions and notes"), |s| s.spell_checking_enabled, |s, v| s.spell_checking_enabled = v, cx),
                ],
                cx,
            )
            .into_any_element(),
            group(
                Some("Reminders"),
                vec![
                    switch_row("auto-reminders", "Enabled", None, |s| s.automatic_reminders_enabled, |s, v| s.automatic_reminders_enabled = v, cx),
                    self.combo_row(
                        "auto-reminders-when",
                        "Automatic reminders",
                        Some("When to remind you about tasks that have a due time"),
                        AUTO_REMINDER_CHOICES.iter().map(|(l, _)| *l).collect(),
                        s.automatic_reminders.min(AUTO_REMINDER_CHOICES.len() - 1),
                        |s, ix| s.automatic_reminders = ix,
                        cx,
                    ),
                ],
                cx,
            )
            .into_any_element(),
        ]
    }

    fn prefs_sidebar(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let s = cx.global::<Settings>().clone();
        let t = theme(cx).clone();
        let width = stepper(
            "sidebar-width",
            format!("{}", s.pane_position as i32),
            |this, window, cx| {
                this.update_settings(window, cx, |s| {
                    s.pane_position = (s.pane_position - 10.).max(200.)
                })
            },
            |this, window, cx| {
                this.update_settings(window, cx, |s| {
                    s.pane_position = (s.pane_position + 10.).min(480.)
                })
            },
            cx,
        );
        // Visible views first (in order), then hidden ones.
        let mut order: Vec<String> = s.views_order_visible.clone();
        order.extend(
            ALL_VIEWS
                .iter()
                .filter(|v| !s.is_view_visible(v))
                .map(|v| v.to_string()),
        );
        let views: Vec<AnyElement> = order
            .into_iter()
            .map(|view| {
                let visible = s.is_view_visible(&view);
                let v_toggle = view.clone();
                let v_up = view.clone();
                let v_down = view.clone();
                div()
                    .id(SharedString::from(format!("view-row-{view}")))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .h(px(44.))
                    .px(px(12.))
                    .child(
                        div()
                            .id(SharedString::from(format!("view-check-{view}")))
                            .cursor_pointer()
                            .child(ui::checkbox(visible, cx))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let v = v_toggle.clone();
                                this.update_settings(window, cx, move |s| s.toggle_view(&v))
                            })),
                    )
                    .child(icon(view_icon(&view), px(16.), filter_color(&view)))
                    .child(
                        div()
                            .flex_1()
                            .text_sm()
                            .when(!visible, |d| d.text_color(t.text_muted))
                            .child(view_title(&view)),
                    )
                    .when(visible, |d| {
                        d.child(
                            ui::icon_button(
                                SharedString::from(format!("view-up-{view}")),
                                "chevron-up",
                                cx,
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    let v = v_up.clone();
                                    this.update_settings(window, cx, move |s| s.move_view(&v, -1))
                                },
                            )),
                        )
                        .child(
                            ui::icon_button(
                                SharedString::from(format!("view-down-{view}")),
                                "chevron-down",
                                cx,
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    let v = v_down.clone();
                                    this.update_settings(window, cx, move |s| s.move_view(&v, 1))
                                },
                            )),
                        )
                    })
                    .into_any_element()
            })
            .collect();
        vec![
            group(
                None,
                vec![
                    switch_row(
                        "show-count",
                        "Show Task Count",
                        None,
                        |s| s.show_tasks_count,
                        |s, v| s.show_tasks_count = v,
                        cx,
                    ),
                    pref_row("sidebar-width-row", "Sidebar Width", None, width, cx)
                        .into_any_element(),
                    switch_row(
                        "filters-list",
                        "List View for Filters",
                        Some("Show filters in a simple list instead of a grid"),
                        |s| s.filters_list_view,
                        |s, v| s.filters_list_view = v,
                        cx,
                    ),
                    switch_row(
                        "status-bar",
                        "Show Status Bar",
                        Some("Zed-style info bar at the bottom of the window"),
                        |s| s.show_status_bar,
                        |s, v| s.show_status_bar = v,
                        cx,
                    ),
                ]
                .into_iter()
                // macOS keeps the title bar: it holds the traffic lights.
                .chain((!crate::platform::NATIVE_CHROME).then(|| {
                    switch_row(
                        "title-bar",
                        "Show Title Bar",
                        Some("Bar at the top with the menu and window buttons. When hidden, they move into the header"),
                        |s| s.show_title_bar,
                        |s, v| s.show_title_bar = v,
                        cx,
                    )
                }))
                .collect(),
                cx,
            )
            .into_any_element(),
            group(Some("Views"), views, cx).into_any_element(),
            div()
                .px(px(4.))
                .text_xs()
                .text_color(t.text_muted)
                .child("Tick the views to show in the sidebar and use the arrows to sort them.")
                .into_any_element(),
        ]
    }

    fn prefs_appearance(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let s = cx.global::<Settings>().clone();
        let t = theme(cx).clone();
        let sets: Vec<AnyElement> = StyleSet::ALL
            .iter()
            .map(|set| {
                let set = *set;
                let selected = s.style_set == set;
                let preview = crate::theme::Theme::new(
                    set,
                    if t.is_dark {
                        Appearance::Dark
                    } else {
                        Appearance::Light
                    },
                    accent_hex(&s.accent),
                );
                let swatch = |hex: Hsla| div().size(px(10.)).rounded_full().bg(hex);
                div()
                    .id(SharedString::from(format!("style-set-{:?}", set)))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .min_h(px(60.))
                    .px(px(12.))
                    .child(
                        div()
                            .flex_shrink_0()
                            .w(px(104.))
                            .h(px(40.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(preview.border)
                            .bg(preview.background)
                            .flex()
                            .items_center()
                            .justify_between()
                            .px(px(8.))
                            .child(div().flex().gap(px(5.)).children(
                                ["inbox", "star", "calendar-days"].map(|name| {
                                    let view = match name {
                                        "star" => "today",
                                        "calendar-days" => "scheduled",
                                        _ => "inbox",
                                    };
                                    ui::icon_in(
                                        set,
                                        name,
                                        px(18.),
                                        filter_color_for(set, preview.is_dark, view),
                                    )
                                }),
                            ))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(3.))
                                    .child(swatch(preview.text))
                                    .child(swatch(preview.accent)),
                            ),
                    )
                    .child(ui::row_text(
                        set.label(),
                        Some(set.description().into()),
                        cx,
                    ))
                    .child(ui::radio(selected, cx))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.update_settings(window, cx, move |s| {
                            s.style_set = set;
                            if set != StyleSet::Classic && s.appearance == Appearance::DarkBlue {
                                s.appearance = Appearance::Dark;
                            }
                        })
                    }))
                    .into_any_element()
            })
            .collect();
        let classic = s.style_set == StyleSet::Classic;
        let themes: Vec<AnyElement> = Appearance::ALL
            .iter()
            .filter(|a| classic || **a != Appearance::DarkBlue)
            .map(|a| {
                let a = *a;
                let selected = s.appearance == a;
                let preview = crate::theme::Theme::new(s.style_set, a, accent_hex(&s.accent));
                div()
                    .id(SharedString::from(format!("theme-{:?}", a)))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .min_h(px(52.))
                    .px(px(12.))
                    .child(
                        div()
                            .flex_shrink_0()
                            .size(px(32.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(preview.border)
                            .bg(preview.background)
                            .flex()
                            .items_end()
                            .p(px(4.))
                            .child(div().h(px(6.)).w_full().rounded(px(3.)).bg(preview.accent)),
                    )
                    .child(ui::row_text(a.label(), Some(a.description().into()), cx))
                    .child(ui::radio(selected, cx))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.update_settings(window, cx, |s| s.appearance = a)
                    }))
                    .into_any_element()
            })
            .collect();
        let swatches =
            div()
                .flex()
                .flex_wrap()
                .gap(px(10.))
                .p(px(12.))
                .children(ACCENTS.iter().map(|(name, hex)| {
                    let name_owned = name.to_string();
                    let selected = s.accent == *name;
                    let color =
                        crate::theme::Theme::new(StyleSet::Classic, Appearance::Light, *hex).accent;
                    div()
                        .id(SharedString::from(format!("accent-{name}")))
                        .size(px(30.))
                        .rounded_full()
                        .bg(color)
                        .cursor_pointer()
                        .border_2()
                        .border_color(if selected { t.text } else { color })
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(selected, |d| d.child(icon("check", px(14.), gpui::white())))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let n = name_owned.clone();
                            this.update_settings(window, cx, move |s| s.accent = n)
                        }))
                }));
        let font = stepper(
            "font-scale",
            format!("{}%", (s.font_scale * 100.).round() as i32),
            |this, window, cx| {
                this.update_settings(window, cx, |s| {
                    s.font_scale = (((s.font_scale - 0.05) * 100.).round() / 100.).max(0.8)
                })
            },
            |this, window, cx| {
                this.update_settings(window, cx, |s| {
                    s.font_scale = (((s.font_scale + 0.05) * 100.).round() / 100.).min(1.6)
                })
            },
            cx,
        );
        vec![
            group(
                None,
                vec![switch_row(
                    "system-appearance",
                    "Use System Settings",
                    Some("Follow the light/dark preference of your desktop"),
                    |s| s.system_appearance,
                    |s, v| s.system_appearance = v,
                    cx,
                )],
                cx,
            )
            .into_any_element(),
            group(Some("Icon & Color Set"), sets, cx).into_any_element(),
            group(Some("Select theme"), themes, cx).into_any_element(),
            if s.style_set.uses_accent() {
                group(
                    Some("Accent Color"),
                    vec![
                        swatches.into_any_element(),
                        switch_row(
                            "system-accent",
                            "Use System Accent Color",
                            Some("Not detected on this desktop yet; the colour above is used"),
                            |s| s.use_system_accent,
                            |s, v| s.use_system_accent = v,
                            cx,
                        ),
                    ],
                    cx,
                )
                .into_any_element()
            } else {
                group(
                    Some("Accent Color"),
                    vec![
                        div()
                            .px(px(12.))
                            .py(px(10.))
                            .text_sm()
                            .text_color(t.text_muted)
                            .child(format!(
                                "{} brings its own accent. Pick Classic to choose one.",
                                s.style_set.label()
                            ))
                            .into_any_element(),
                    ],
                    cx,
                )
                .into_any_element()
            },
            group(
                Some("Font Size"),
                vec![pref_row("font-scale-row", "Text Scale", None, font, cx).into_any_element()],
                cx,
            )
            .into_any_element(),
        ]
    }

    fn prefs_calendar(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        vec![
            group(
                None,
                vec![switch_row(
                    "calendar",
                    "Show Calendar Events",
                    Some("Display events from your calendars in Metis"),
                    |s| s.calendar_enabled,
                    |s, v| s.calendar_enabled = v,
                    cx,
                )],
                cx,
            )
            .into_any_element(),
            group(
                Some("Calendars"),
                vec![
                    pref_row(
                        "no-cal",
                        "No calendar sources found",
                        Some("Calendar integration is not available in this build"),
                        div(),
                        cx,
                    )
                    .opacity(0.6)
                    .into_any_element(),
                ],
                cx,
            )
            .into_any_element(),
        ]
    }

    fn prefs_quick_add(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = theme(cx).clone();
        vec![
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .p(px(12.))
                .rounded(px(10.))
                .bg(t.elevated)
                .border_1()
                .border_color(t.border_variant)
                .child(
                    div().text_sm().child(
                        "Press A anywhere in Metis, or click the + button, to open Quick Add.",
                    ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(ui::kbd("A", cx))
                        .child(div().text_xs().text_color(t.text_muted).child("Quick Add")),
                )
                .into_any_element(),
            group(
                Some("Settings"),
                vec![
                    switch_row(
                        "qa-last-project",
                        "Save Last Selected Project",
                        Some("If unchecked, the default project selected is Inbox"),
                        |s| s.quick_add_save_last_project,
                        |s, v| s.quick_add_save_last_project = v,
                        cx,
                    ),
                    switch_row(
                        "qa-keep-adding",
                        "Keep Adding",
                        Some("Keep Quick Add open after creating a task"),
                        |s| s.quick_add_create_more,
                        |s, v| s.quick_add_create_more = v,
                        cx,
                    ),
                    switch_row(
                        "qa-keep-props",
                        "Keep Task Properties",
                        Some("When 'Keep adding' is enabled, preserve priority and labels"),
                        |s| s.quick_add_keep_properties,
                        |s, v| s.quick_add_keep_properties = v,
                        cx,
                    ),
                ],
                cx,
            )
            .into_any_element(),
        ]
    }

    fn prefs_backups(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let s = cx.global::<Settings>().clone();
        let t = theme(cx).clone();
        let keep = stepper(
            "backup-count",
            if s.backup_max_count == 0 {
                "All".to_string()
            } else {
                s.backup_max_count.to_string()
            },
            |this, window, cx| {
                this.update_settings(window, cx, |s| {
                    s.backup_max_count = s.backup_max_count.saturating_sub(1)
                })
            },
            |this, window, cx| {
                this.update_settings(window, cx, |s| {
                    s.backup_max_count = (s.backup_max_count + 1).min(365)
                })
            },
            cx,
        );
        let location = Workspace::backup_dir(cx).display().to_string();
        let backups: Vec<AnyElement> = if self.backups.is_empty() {
            vec![
                pref_row("no-backups", "No backups yet", None, div(), cx)
                    .opacity(0.6)
                    .into_any_element(),
            ]
        } else {
            self.backups
                .iter()
                .take(10)
                .enumerate()
                .map(|(ix, name)| {
                    let path = Workspace::backup_dir(cx).join(name);
                    pref_row(
                        ("backup", ix),
                        name.clone(),
                        None,
                        Button::new(("restore", ix))
                            .label("Restore")
                            .small()
                            .ghost()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.modal = Some(Modal::ConfirmRestore(path.clone()));
                                cx.notify();
                            })),
                        cx,
                    )
                    .into_any_element()
                })
                .collect()
        };
        let external_db = crate::import::find_external_db();
        let external_rows: Vec<AnyElement> = self
            .external_backups
            .iter()
            .take(8)
            .enumerate()
            .map(|(ix, b)| {
                let path = b.path.clone();
                let empty = b.tasks == 0;
                let title = if b.date.is_empty() {
                    b.path
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or_default()
                } else {
                    format!("Backup from another app · {}", b.date)
                };
                let subtitle = if empty {
                    "Empty backup".to_string()
                } else {
                    format!("{} tasks · {} projects", b.tasks, b.projects)
                };
                pref_row(
                    ("external-backup", ix),
                    title,
                    Some(subtitle.as_str()),
                    Button::new(("external-backup-import", ix))
                        .label("Import")
                        .small()
                        .outline()
                        .disabled(empty)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.modal = Some(Modal::ConfirmImport(path.clone()));
                            cx.notify();
                        })),
                    cx,
                )
                .opacity(if empty { 0.6 } else { 1.0 })
                .into_any_element()
            })
            .collect();
        vec![
            group(
                None,
                vec![
                    switch_row(
                        "backup-auto",
                        "Automatic Daily Backup",
                        Some("Creates a backup the first time Metis starts each day"),
                        |s| s.backup_automatic,
                        |s, v| s.backup_automatic = v,
                        cx,
                    ),
                    pref_row(
                        "backup-keep",
                        "Backups to Keep",
                        Some("Older backups are removed automatically. Zero keeps them all"),
                        keep,
                        cx,
                    )
                    .into_any_element(),
                    pref_row(
                        "backup-location",
                        "Backup Location",
                        Some(location.as_str()),
                        div(),
                        cx,
                    )
                    .into_any_element(),
                ],
                cx,
            )
            .into_any_element(),
            div()
                .id("create-backup")
                .flex()
                .justify_center()
                .items_center()
                .gap(px(8.))
                .h(px(36.))
                .rounded(px(8.))
                .bg(t.accent)
                .text_color(t.on_accent)
                .text_sm()
                .font_weight(FontWeight::BOLD)
                .cursor_pointer()
                .hover(|s| s.opacity(0.9))
                .child(icon("hard-drive-download", px(16.), t.on_accent))
                .child("Create Backup Now")
                .on_click(cx.listener(|this, _, _, cx| this.create_backup(cx)))
                .into_any_element(),
            group(Some("Recent Backups"), backups, cx).into_any_element(),
            div()
                .flex()
                .justify_end()
                .child(
                    Button::new("restore-file")
                        .label("Restore from File…")
                        .small()
                        .outline()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.pick_file("Restore", Modal::ConfirmRestore, cx)
                        })),
                )
                .into_any_element(),
            group(
                Some("Import from Another App"),
                vec![
                    pref_row(
                        "external-db",
                        "Database on this computer",
                        Some(
                            external_db
                                .as_ref()
                                .map(|p| p.display().to_string())
                                .unwrap_or_else(|| "No database found".into())
                                .as_str(),
                        ),
                        Button::new("external-import-db")
                            .label("Import")
                            .small()
                            .primary()
                            .disabled(external_db.is_none())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(path) = external_db.clone() {
                                    this.modal = Some(Modal::ConfirmImport(path));
                                    cx.notify();
                                }
                            })),
                        cx,
                    )
                    .into_any_element(),
                    // The other app's own backups, newest first.
                ]
                .into_iter()
                .chain(external_rows)
                .chain([pref_row(
                    "external-file",
                    "Other backup or database file",
                    Some(
                        "Choose a .json backup or database.db — or drop the file onto this window",
                    ),
                    Button::new("external-import-file")
                        .label("Choose File…")
                        .small()
                        .outline()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.pick_file("Import", Modal::ConfirmImport, cx)
                        })),
                    cx,
                )
                .into_any_element()])
                .collect(),
                cx,
            )
            .into_any_element(),
            div()
                .px(px(4.))
                .text_xs()
                .text_color(t.text_muted)
                .child(format!("Database: {}", Store::db_path().display()))
                .into_any_element(),
        ]
    }

    // ----- other modals -----------------------------------------------------

    pub fn render_modal(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let modal = self.modal.clone()?;
        let t = theme(cx).clone();
        let (content, top) = match modal {
            Modal::Preferences(page) => (self.render_preferences(page, window, cx), false),
            Modal::QuickAdd {
                project,
                section,
                parent,
            } => (self.render_quick_add(project, section, parent, cx), true),
            Modal::QuickFind => (self.render_quick_find(cx), true),
            Modal::NewProject { color } => (
                self.render_name_dialog("New Project", "Create", Some(color), cx),
                true,
            ),
            Modal::NewSection { project } => {
                let name = self
                    .store
                    .project(project)
                    .map(|p| p.name.clone())
                    .unwrap_or_default();
                let _ = name;
                (
                    self.render_name_dialog("New Section", "Add Section", None, cx),
                    true,
                )
            }
            Modal::Shortcuts => (self.render_shortcuts(cx), false),
            Modal::About => (self.render_about(cx), false),
            Modal::Productivity => (self.render_productivity_dialog(window, cx), false),
            Modal::ConfirmRestore(path) => (self.render_confirm_restore(path, cx), false),
            Modal::ConfirmImport(path) => (self.render_confirm_import(path, cx), false),
            Modal::Notarize(target) => (self.render_notarize_dialog(target, cx), false),
            Modal::RecoveryPhrase => (self.render_recovery_phrase(cx), false),
            Modal::RestorePhrase => (self.render_restore_phrase(cx), false),
            Modal::Description(id) => (self.render_description_dialog(id, cx), false),
            Modal::TeamPhrase => (self.render_team_phrase(cx), false),
            Modal::TeamPhraseEntry => (self.render_team_phrase_entry(cx), false),
            Modal::TeamCreate(project) => (self.render_team_create(project, cx), false),
            Modal::TeamJoin(path) => (self.render_team_join(path, cx), false),
            Modal::TeamSettings(team) => (self.render_team_settings(team, cx), false),
            Modal::TeamPropose(team) => (self.render_team_propose(team, cx), false),
            Modal::TeamLeadOffer(team) => (self.render_team_lead_offer(team, cx), false),
            Modal::Habit(id) => (self.render_habit_dialog(id, cx), true),
            Modal::DeleteHabit(id) => (self.render_delete_habit(id, cx), false),
            Modal::SealWeek(start) => (self.render_seal_dialog(start, cx), false),
            Modal::Stake(habit) => (self.render_stake_dialog(habit, cx), false),
            Modal::Stakes => (self.render_stakes_modal(cx), false),
        };
        Some(
            div()
                .id("modal-backdrop")
                .absolute()
                .inset_0()
                .bg(t.overlay)
                .flex()
                .justify_center()
                .when(top, |d| d.items_start().pt(px(96.)))
                .when(!top, |d| d.items_center())
                .p(px(24.))
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        if this.menu.take().is_some() {
                            cx.notify();
                        } else {
                            this.close_modal(window, cx);
                        }
                    }),
                )
                .child(content)
                .into_any_element(),
        )
    }

    pub(crate) fn dialog_frame(
        &self,
        id: &'static str,
        width: f32,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let t = theme(cx).clone();
        div()
            .id(id)
            .occlude()
            .w(px(width))
            .flex()
            .flex_col()
            .rounded(px(12.))
            .bg(t.elevated)
            .border_1()
            .border_color(t.border)
            .shadow_lg()
            .overflow_hidden()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    // Clicking inside a dialog closes an open popover but not the dialog.
                    if this.menu.take().is_some() {
                        cx.notify();
                    }
                    cx.stop_propagation();
                }),
            )
    }

    /// Add dialog (Quick Add): name, description, a toolbar for
    /// date · labels · priority · reminders · deadline · pin, and a footer with
    /// the target "Project → Section" and the send button.
    fn render_quick_add(
        &mut self,
        project: crate::store::Id,
        section: Option<crate::store::Id>,
        parent: Option<crate::store::Id>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use crate::content::format_time;
        let t = theme(cx).clone();
        let s = cx.global::<Settings>().clone();
        let clock = s.clock_format;
        let draft = self.quick_draft.clone();
        let text = self.quick_input.read(cx).value().to_string();
        let parsed =
            crate::quick_parse::parse(&text, crate::store::today(), s.smart_date_recognition);

        // What will be saved: toolbar choices win over parsed text.
        let due = draft.due.unwrap_or(parsed.due);
        let due_time = draft.due_time.or(parsed.due_time);
        let priority = draft
            .priority
            .or(parsed.priority)
            .unwrap_or(s.default_priority);
        let label_count = draft.labels.len() + parsed.labels.len();
        let target = parsed
            .project
            .as_ref()
            .and_then(|n| {
                self.store
                    .projects
                    .iter()
                    .find(|p| p.name.eq_ignore_ascii_case(n))
            })
            .or_else(|| self.store.project(project))
            .cloned();
        let section_name = section
            .and_then(|id| self.store.section(id))
            .map(|s| s.name.clone())
            .unwrap_or_else(|| "No Section".into());
        let parent_name = parent
            .and_then(|id| self.store.item(id))
            .map(|i| i.content.clone());
        let date_label = match (due, due_time) {
            (Some(d), Some(tm)) => format!(
                "{}, {}",
                crate::content::friendly_date(d),
                format_time(tm, clock)
            ),
            (Some(d), None) => crate::content::friendly_date(d),
            _ => "Date".to_string(),
        };

        let tool = |key: &'static str,
                    icon_name: &'static str,
                    active: bool,
                    color: Option<gpui::Hsla>,
                    _cx: &mut Context<Self>| {
            div()
                .id(key)
                .relative()
                .flex()
                .items_center()
                .justify_center()
                .size(px(30.))
                .rounded(px(6.))
                .cursor_pointer()
                .when(active, |d| d.bg(t.element_selected))
                .hover(|s| s.bg(t.element_hover))
                .child(icon(
                    icon_name,
                    px(17.),
                    color.unwrap_or(if active { t.accent } else { t.text }),
                ))
                .child(self.track_anchor(key))
                .into_any_element()
        };
        let date_button = div()
            .id("qa-date")
            .relative()
            .flex()
            .items_center()
            .gap(px(6.))
            .h(px(30.))
            .px(px(6.))
            .rounded(px(6.))
            .cursor_pointer()
            .hover(|s| s.bg(t.element_hover))
            .text_sm()
            .font_weight(FontWeight::BOLD)
            .text_color(if due.is_some() { t.accent } else { t.text })
            .child(icon(
                "calendar-days",
                px(16.),
                if due.is_some() { t.accent } else { t.text },
            ))
            .child(date_label)
            .child(self.track_anchor("qa-date"))
            .on_click(cx.listener(move |this, _, window, cx| {
                let items = quick_date_menu(clock);
                this.open_menu_below("qa-date", false, items, window, cx)
            }));

        let labels_tool = tool("qa-labels", "tag", label_count > 0, None, cx);
        let priority_tool = tool(
            "qa-priority",
            "flag",
            priority < 4,
            (priority < 4).then(|| t.priority_color(priority)),
            cx,
        );
        let reminder_tool = tool(
            "qa-reminder",
            "alarm-clock",
            draft.reminder.is_some(),
            None,
            cx,
        );
        let deadline_tool = tool(
            "qa-deadline",
            "clock-fading",
            draft.deadline.is_some(),
            None,
            cx,
        );
        let pin_tool = tool("qa-pin", "pin", draft.pinned, None, cx);

        let editor =
            div()
                .flex()
                .flex_col()
                .mx(px(12.))
                .rounded(px(10.))
                .border_1()
                .border_color(t.border_variant)
                .bg(t.elevated)
                .child(
                    div()
                        .px(px(4.))
                        .py(px(4.))
                        .border_b_1()
                        .border_color(t.border_variant)
                        .text_base()
                        .child(Input::new(&self.quick_input).appearance(false)),
                )
                .child(
                    div()
                        .px(px(4.))
                        .pt(px(4.))
                        .text_sm()
                        .child(Input::new(&self.quick_description).appearance(false)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(2.))
                        .px(px(8.))
                        .pb(px(8.))
                        .child(date_button)
                        .child(div().flex_1())
                        .child(
                            div()
                                .id("qa-labels-wrap")
                                .child(labels_tool)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    let items = this.quick_label_menu();
                                    this.open_menu_below("qa-labels", false, items, window, cx)
                                })),
                        )
                        .child(div().id("qa-priority-wrap").child(priority_tool).on_click(
                            cx.listener(|this, _, window, cx| {
                                let items = quick_priority_menu(theme(cx));
                                this.open_menu_below("qa-priority", false, items, window, cx)
                            }),
                        ))
                        .child(div().id("qa-reminder-wrap").child(reminder_tool).on_click(
                            cx.listener(|this, _, window, cx| {
                                let current = this.quick_draft.reminder;
                                let items = quick_reminder_menu(current);
                                this.open_menu_below("qa-reminder", true, items, window, cx)
                            }),
                        ))
                        .child(div().id("qa-deadline-wrap").child(deadline_tool).on_click(
                            cx.listener(|this, _, window, cx| {
                                let items = quick_deadline_menu();
                                this.open_menu_below("qa-deadline", true, items, window, cx)
                            }),
                        ))
                        .child(
                            div()
                                .id("qa-pin-wrap")
                                .child(pin_tool)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.quick_draft.pinned = !this.quick_draft.pinned;
                                    cx.notify();
                                })),
                        ),
                );

        let project_label = target.as_ref().map(|p| p.name.clone()).unwrap_or_default();
        let project_emoji = target.as_ref().map(|p| p.emoji.clone()).unwrap_or_default();
        let footer = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(16.))
            .py(px(10.))
            .child(
                div()
                    .id("qa-target")
                    .relative()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(4.))
                    .py(px(2.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(t.element_hover))
                    .text_sm()
                    .font_weight(FontWeight::BOLD)
                    .text_color(t.text_muted)
                    .when(!project_emoji.is_empty(), |d| {
                        d.child(project_emoji.clone())
                    })
                    .when(project_emoji.is_empty(), |d| {
                        d.child(icon(
                            if target.as_ref().is_some_and(|p| p.is_inbox) {
                                "inbox"
                            } else {
                                "folder"
                            },
                            px(15.),
                            t.text_muted,
                        ))
                    })
                    .child(project_label)
                    .child(icon("arrow-right", px(14.), t.text_muted))
                    .child(section_name)
                    .child(self.track_anchor("qa-target"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let items = this.quick_target_menu(parent);
                        this.open_menu_below("qa-target", false, items, window, cx)
                    })),
            )
            .child(div().flex_1())
            .when_some(parent_name, |d, name| {
                d.child(
                    div()
                        .id("qa-subtask")
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .max_w(px(200.))
                        .text_xs()
                        .text_color(t.text_muted)
                        .child(icon("corner-down-right", px(16.), t.text_muted))
                        .child(div().truncate().child(name.clone()))
                        .tooltip(move |w, cx| {
                            crate::sidebar::tooltip(&format!("Sub-task of “{name}”"), w, cx)
                        }),
                )
            })
            .child(
                div()
                    .id("qa-send")
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(32.))
                    .rounded(px(8.))
                    .bg(t.accent)
                    .cursor_pointer()
                    .when(parsed.content.trim().is_empty(), |d| d.opacity(0.5))
                    .hover(|s| s.opacity(0.9))
                    .child(icon("send-horizontal", px(16.), t.on_accent))
                    .tooltip(|w, cx| crate::sidebar::tooltip("Add  Enter", w, cx))
                    .on_click(cx.listener(|this, _, window, cx| this.submit_quick_add(window, cx))),
            );

        self.dialog_frame("quick-add", 620., cx)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(4.))
                    .px(px(10.))
                    .pt(px(8.))
                    .pb(px(6.))
                    .child(
                        ui::icon_button("qa-tips", "lightbulb", cx).tooltip(|w, cx| {
                            crate::sidebar::tooltip(
                                "Type naturally: “Pay rent friday 9am p2 #Home @bills” sets the date, time, priority, project and labels",
                                w,
                                cx,
                            )
                        }),
                    )
                    .child(
                        div()
                            .id("qa-close")
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(24.))
                            .rounded_full()
                            .bg(t.element_hover)
                            .cursor_pointer()
                            .hover(|s| s.bg(t.element_active))
                            .child(icon("x", px(14.), t.text))
                            .on_click(cx.listener(|this, _, window, cx| this.close_modal(window, cx))),
                    ),
            )
            .child(editor)
            .child(footer)
            .into_any_element()
    }

    /// Toggle labels for the add dialog (existing labels).
    fn quick_label_menu(&self) -> Vec<MenuItem> {
        let mut items = vec![MenuItem::Header("Labels".into())];
        for label in &self.store.labels {
            let lid = label.id;
            items.push(
                MenuItem::entry(label.name.clone(), move |this, _, cx| {
                    let labels = &mut this.quick_draft.labels;
                    if let Some(ix) = labels.iter().position(|l| *l == lid) {
                        labels.remove(ix);
                    } else {
                        labels.push(lid);
                    }
                    cx.notify();
                })
                .icon("tag", Some(crate::theme::item_color(&label.color)))
                .checked(self.quick_draft.labels.contains(&lid)),
            );
        }
        items.push(MenuItem::Header(
            "Type @name in the title to create a label".into(),
        ));
        items
    }

    /// Project / section picker for the add dialog.
    fn quick_target_menu(&self, parent: Option<crate::store::Id>) -> Vec<MenuItem> {
        let mut items = vec![MenuItem::Header("Add to".into())];
        for p in self.store.projects.iter().filter(|p| !p.is_archived) {
            let pid = p.id;
            items.push(
                MenuItem::entry(p.name.clone(), move |this, _, cx| {
                    this.modal = Some(Modal::QuickAdd {
                        project: pid,
                        section: None,
                        parent,
                    });
                    cx.notify();
                })
                .icon(
                    if p.is_inbox { "inbox" } else { "folder" },
                    Some(crate::theme::item_color(&p.color)),
                ),
            );
            for sec in self.store.sections_of(p.id) {
                let sid = sec.id;
                items.push(
                    MenuItem::entry(format!("    {}", sec.name), move |this, _, cx| {
                        this.modal = Some(Modal::QuickAdd {
                            project: pid,
                            section: Some(sid),
                            parent,
                        });
                        cx.notify();
                    })
                    .icon("list", None),
                );
            }
        }
        items
    }
    fn render_quick_find(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let results = self.search_results(cx);
        self.dialog_frame("quick-find", 560., cx)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(14.))
                    .h(px(46.))
                    .border_b_1()
                    .border_color(t.border_variant)
                    .child(icon("search", px(16.), t.text_muted))
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&self.find_input).appearance(false)),
                    ),
            )
            .child(
                div()
                    .id("find-results")
                    .max_h(px(380.))
                    .overflow_y_scroll()
                    .p(px(6.))
                    .when(results.is_empty(), |d| {
                        d.child(
                            div()
                                .p(px(16.))
                                .text_sm()
                                .text_color(t.text_muted)
                                .child("No results"),
                        )
                    })
                    .children(results.into_iter().enumerate().map(|(ix, r)| {
                        let target = r.target.clone();
                        div()
                            .id(("find", ix))
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .h(px(34.))
                            .px(px(10.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .when(ix == 0, |d| d.bg(t.element_selected))
                            .hover(|s| s.bg(t.element_hover))
                            .child(icon(r.icon, px(14.), r.color))
                            .child(div().flex_1().truncate().text_sm().child(r.title))
                            .child(div().text_xs().text_color(t.text_muted).child(r.kind))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_search_target(target.clone(), window, cx)
                            }))
                    })),
            )
            .into_any_element()
    }

    fn render_name_dialog(
        &mut self,
        title: &'static str,
        action: &'static str,
        color: Option<&'static str>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = theme(cx).clone();
        let can_submit = !self.name_input.read(cx).value().trim().is_empty();
        self.dialog_frame("name-dialog", 420., cx)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(px(46.))
                    .text_sm()
                    .font_weight(FontWeight::BOLD)
                    .child(title),
            )
            .child(
                div()
                    .mx(px(16.))
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(t.accent)
                    .bg(t.background)
                    .child(Input::new(&self.name_input).appearance(false)),
            )
            .when_some(color, |d, current| {
                d.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(px(8.))
                        .px(px(16.))
                        .pt(px(12.))
                        .children(crate::theme::ITEM_COLORS.iter().map(|(name, _)| {
                            let name: &'static str = name;
                            let c = item_color(name);
                            div()
                                .id(name)
                                .size(px(22.))
                                .rounded_full()
                                .bg(c)
                                .cursor_pointer()
                                .border_2()
                                .border_color(if name == current { t.text } else { c })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.modal = Some(Modal::NewProject { color: name });
                                    cx.notify();
                                }))
                        })),
                )
            })
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .p(px(16.))
                    .child(
                        div()
                            .id("name-cancel")
                            .px(px(14.))
                            .py(px(6.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .bg(t.element_hover)
                            .hover(|s| s.bg(t.element_active))
                            .child("Cancel")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.close_modal(window, cx)),
                            ),
                    )
                    .child(
                        div()
                            .id("name-ok")
                            .px(px(14.))
                            .py(px(6.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .bg(t.accent)
                            .text_color(t.on_accent)
                            .when(!can_submit, |d| d.opacity(0.5))
                            .child(action)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.submit_name(window, cx)),
                            ),
                    ),
            )
            .into_any_element()
    }

    pub fn submit_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.name_input.read(cx).value().trim().to_string();
        if name.is_empty() {
            return;
        }
        match self.modal.clone() {
            Some(Modal::NewProject { color }) => match self.store.add_project(&name, "", color) {
                Ok(id) => {
                    self.close_modal(window, cx);
                    self.navigate(crate::workspace::View::Project(id), window, cx);
                }
                Err(err) => self.show_error(err, cx),
            },
            Some(Modal::NewSection { project }) => match self.store.add_section(project, &name) {
                Ok(_) => {
                    self.close_modal(window, cx);
                    if self.view != crate::workspace::View::Project(project) {
                        self.navigate(crate::workspace::View::Project(project), window, cx);
                    }
                }
                Err(err) => self.show_error(err, cx),
            },
            _ => {}
        }
    }

    fn render_shortcuts(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let sections: [(&str, &[(&str, &str)]); 3] = [
            (
                "Used Anywhere",
                &[
                    ("A", "Create a New Task"),
                    ("P", "Create a New Project"),
                    ("S", "Create a New Section in a Project"),
                    ("Ctrl+F / Ctrl+K", "Open Quick Find"),
                ],
            ),
            (
                "Control Windows",
                &[
                    ("Ctrl+Q", "Quit"),
                    ("Ctrl+,", "Open Preferences"),
                    ("M", "Toggle Sidebar"),
                    ("F1", "Open Keyboard Shortcuts"),
                    ("Esc", "Close / collapse"),
                ],
            ),
            (
                "Navigation",
                &[
                    ("Ctrl+H", "Open Homepage"),
                    ("Ctrl+I", "Open Inbox"),
                    ("Ctrl+T", "Open Today"),
                    ("Ctrl+U", "Open Scheduled"),
                    ("Ctrl+L", "Open Labels"),
                    ("Ctrl+P", "Open Pinboard"),
                    ("Ctrl+1…9", "Open the Nth Project"),
                    ("Ctrl+PgDn / PgUp", "Next / Previous Project"),
                ],
            ),
        ];
        self.dialog_frame("shortcuts", 520., cx)
            .max_h(px(640.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(46.))
                    .px(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .justify_center()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .child("Keyboard Shortcuts"),
                    )
                    .child(
                        ui::icon_button("shortcuts-close", "x", cx).on_click(
                            cx.listener(|this, _, window, cx| this.close_modal(window, cx)),
                        ),
                    ),
            )
            .child(
                div()
                    .id("shortcuts-scroll")
                    .overflow_y_scroll()
                    .px(px(16.))
                    .pb(px(16.))
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .children(sections.iter().map(|(title, rows)| {
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(t.text_muted)
                                    .child(title.to_string()),
                            )
                            .children(rows.iter().map(|(k, d)| {
                                div()
                                    .flex()
                                    .items_center()
                                    .h(px(30.))
                                    .child(div().flex_1().text_sm().child(d.to_string()))
                                    .child(ui::kbd(k, cx))
                            }))
                    })),
            )
            .into_any_element()
    }

    /// Large description editor opened from the details panel's expand button.
    fn render_description_dialog(&mut self, id: Id, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let title = self
            .store
            .item(id)
            .map(|i| i.content.clone())
            .unwrap_or_default();
        self.dialog_frame("description-dialog", 700., cx)
            .h(px(500.))
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .h(px(46.))
                    .px(px(48.))
                    .flex_shrink_0()
                    .child(
                        div()
                            .truncate()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(t.text)
                            .child(title),
                    )
                    .child(
                        div().absolute().right(px(10.)).top(px(9.)).child(
                            ui::icon_button("description-close", "x", cx)
                                .tooltip(|w, cx| crate::sidebar::tooltip("Close  Esc", w, cx))
                                .on_click(
                                    cx.listener(|this, _, window, cx| this.close_modal(window, cx)),
                                ),
                        ),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .px(px(8.))
                    .pb(px(12.))
                    .text_base()
                    .child(
                        Input::new(&self.description_input)
                            .appearance(false)
                            .h_full(),
                    ),
            )
            .into_any_element()
    }

    fn render_about(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        self.dialog_frame("about", 360., cx)
            .items_center()
            .gap(px(8.))
            .p(px(24.))
            // The app icon: black tile in light themes, white in dark ones.
            .child(
                div()
                    .size(px(72.))
                    .rounded(px(16.))
                    .bg(t.text)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        gpui::svg()
                            .path("icons/metis-mark.svg")
                            .w(px(38.))
                            .h(px(42.))
                            .text_color(t.background),
                    ),
            )
            .child(div().text_lg().font_weight(FontWeight::BOLD).child("Metis"))
            .child(
                div()
                    .text_sm()
                    .text_color(t.text_muted)
                    .child(format!("Version {}", env!("METIS_VERSION"))),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(t.text_muted)
                    .child("Your light private project management system"),
            )
            .child(
                div()
                    .pt(px(8.))
                    .text_xs()
                    .text_color(t.text_placeholder)
                    .child("Chrome after Zed · built with GPUI"),
            )
            .child(self.render_update_section(cx))
            .child(
                div()
                    .id("about-close")
                    .mt(px(12.))
                    .px(px(16.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .bg(t.element_hover)
                    .child("Close")
                    .on_click(cx.listener(|this, _, window, cx| this.close_modal(window, cx))),
            )
            .into_any_element()
    }
}

// ----- quick find -----------------------------------------------------------

#[derive(Clone)]
pub enum SearchTarget {
    View(crate::workspace::View),
    Item(crate::store::Id),
}

pub struct SearchResult {
    pub title: String,
    pub kind: &'static str,
    pub icon: &'static str,
    pub color: gpui::Hsla,
    pub target: SearchTarget,
}

impl Workspace {
    fn search_results(&self, cx: &mut Context<Self>) -> Vec<SearchResult> {
        let t = theme(cx).clone();
        let query = self.find_input.read(cx).value().to_lowercase();
        let matches = |s: &str| query.is_empty() || s.to_lowercase().contains(&query);
        let mut out = Vec::new();
        for v in ALL_VIEWS {
            if matches(view_title(v)) {
                out.push(SearchResult {
                    title: view_title(v).into(),
                    kind: "View",
                    icon: view_icon(v),
                    color: filter_color(v),
                    target: SearchTarget::View(crate::workspace::View::Filter(v.into())),
                });
            }
        }
        for p in self
            .store
            .projects
            .iter()
            .filter(|p| !p.is_inbox && matches(&p.name))
        {
            out.push(SearchResult {
                title: p.name.clone(),
                kind: "Project",
                icon: "folder",
                color: item_color(&p.color),
                target: SearchTarget::View(crate::workspace::View::Project(p.id)),
            });
        }
        for l in self.store.labels.iter().filter(|l| matches(&l.name)) {
            out.push(SearchResult {
                title: format!("@{}", l.name),
                kind: "Label",
                icon: "tag",
                color: item_color(&l.color),
                target: SearchTarget::View(crate::workspace::View::Label(l.id)),
            });
        }
        if !query.is_empty() {
            for i in self
                .store
                .items
                .iter()
                .filter(|i| matches(&i.content) || matches(&i.description))
            {
                out.push(SearchResult {
                    title: i.content.clone(),
                    kind: if i.checked { "Completed" } else { "Task" },
                    icon: if i.checked { "circle-check" } else { "circle" },
                    color: t.priority_color(i.priority),
                    target: SearchTarget::Item(i.id),
                });
            }
        }
        out.truncate(50);
        out
    }

    pub fn open_first_search_result(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(r) = self.search_results(cx).into_iter().next() {
            self.open_search_target(r.target, window, cx);
        }
    }

    fn open_search_target(
        &mut self,
        target: SearchTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_modal(window, cx);
        match target {
            SearchTarget::View(view) => self.navigate(view, window, cx),
            SearchTarget::Item(id) => {
                let Some(item) = self.store.item(id).cloned() else {
                    return;
                };
                let view = if item.project_id == self.store.inbox_id() {
                    crate::workspace::View::Filter("inbox".into())
                } else {
                    crate::workspace::View::Project(item.project_id)
                };
                self.navigate(view, window, cx);
                if !item.checked {
                    self.toggle_expanded(id, window, cx);
                } else {
                    self.show_completed = true;
                }
            }
        }
    }
}

// ----- productivity, restore and import dialogs -----------------------------

impl Workspace {
    pub(crate) fn dialog_header(
        &self,
        title: &'static str,
        close_id: &'static str,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        div()
            .flex()
            .items_center()
            .h(px(46.))
            .px(px(12.))
            .flex_shrink_0()
            .child(
                div()
                    .flex_1()
                    .flex()
                    .justify_center()
                    .text_sm()
                    .font_weight(FontWeight::BOLD)
                    .child(title),
            )
            .child(
                ui::icon_button(close_id, "x", cx)
                    .on_click(cx.listener(|this, _, window, cx| this.close_modal(window, cx))),
            )
    }

    fn render_productivity_dialog(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let body = self.render_productivity(window, cx);
        self.dialog_frame("productivity", 760., cx)
            .max_h(px(720.))
            .bg(theme(cx).background)
            .child(self.dialog_header("Summary & Productivity", "productivity-close", cx))
            .child(
                div()
                    .id("productivity-scroll")
                    .overflow_y_scroll()
                    .px(px(16.))
                    .pb(px(16.))
                    .child(body),
            )
            .into_any_element()
    }

    fn render_confirm_restore(
        &mut self,
        path: std::path::PathBuf,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use crate::import::FileKind;
        let t = theme(cx).clone();
        // Preview what's in the file before touching anything. Both Metis
        // backups and other apps' backups/databases can be restored.
        let kind = crate::import::detect_file(&path);
        let (summary, valid) = match kind {
            FileKind::MetisBackup => {
                let preview = std::fs::read_to_string(&path)
                    .ok()
                    .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok());
                let count = |key: &str| {
                    preview
                        .as_ref()
                        .and_then(|v| v.get(key))
                        .and_then(|v| v.as_array())
                        .map(|a| a.len())
                        .unwrap_or(0)
                };
                (
                    format!(
                        "Metis backup · {} projects · {} sections · {} tasks · {} labels",
                        count("projects"),
                        count("sections"),
                        count("items"),
                        count("labels")
                    ),
                    true,
                )
            }
            FileKind::External => match crate::import::read_external_file(&path) {
                Ok(d) if d.items.is_empty() && d.projects.iter().all(|p| p.inbox) => (
                    "This backup is empty — there is nothing to restore.".to_string(),
                    false,
                ),
                Ok(d) => (
                    format!(
                        "Backup from another app · {} projects · {} sections · {} tasks · {} labels",
                        d.projects.iter().filter(|p| !p.inbox).count(),
                        d.sections.len(),
                        d.items.len(),
                        d.labels.len()
                    ),
                    true,
                ),
                Err(err) => (format!("{err:#}"), false),
            },
            FileKind::Unknown => ("This file is not a supported backup.".to_string(), false),
        };
        let current = self.store.items.len();
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let target = path.clone();
        let import_path = path.clone();

        let buttons = if valid {
            let mut row = div().flex().justify_end().gap(px(8.)).p(px(16.)).child(
                Button::new("restore-cancel")
                    .label("Cancel")
                    .ghost()
                    .on_click(cx.listener(|this, _, window, cx| this.close_modal(window, cx))),
            );
            if kind == FileKind::External {
                // Keep current data and add the backup instead.
                row = row.child(
                    Button::new("restore-import-instead")
                        .label("Import Instead")
                        .outline()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.import_preview = None;
                            this.modal = Some(Modal::ConfirmImport(import_path.clone()));
                            cx.notify();
                        })),
                );
            }
            row.child(
                Button::new("restore-ok")
                    .label("Restore")
                    .danger()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.restore_backup(target.clone(), window, cx)
                    })),
            )
        } else {
            div().flex().justify_end().p(px(16.)).child(
                Button::new("restore-invalid-close")
                    .label("Close")
                    .on_click(cx.listener(|this, _, window, cx| this.close_modal(window, cx))),
            )
        };

        self.dialog_frame("confirm-restore", 500., cx)
            .child(self.dialog_header("Restore Backup", "restore-close", cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .px(px(16.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(icon("history", px(20.), t.accent))
                            .child(div().min_w_0().truncate().text_sm().font_weight(FontWeight::BOLD).child(name)),
                    )
                    .child(div().text_sm().text_color(if valid { t.text } else { t.danger }).child(summary))
                    .when(valid, |d| {
                        d.child(
                            div()
                                .flex()
                                .gap(px(8.))
                                .p(px(10.))
                                .rounded(px(8.))
                                .bg(t.danger.opacity(0.1))
                                .child(icon("triangle-alert", px(16.), t.danger))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(4.))
                                        .flex_1()
                                        .min_w_0()
                                        .text_xs()
                                        .text_color(t.text)
                                        .child(div().font_weight(FontWeight::BOLD).child(format!(
                                            "Restoring replaces all current projects, tasks and labels ({current} tasks) with the contents of this backup."
                                        )))
                                        .child(div().text_color(t.text_muted).child(
                                            "A backup of your current data is saved first, so you can restore it again from the list.",
                                        ))
                                        .when(kind == FileKind::External, |d| {
                                            d.child(div().text_color(t.text_muted).child(
                                                "To keep your current data and add this backup to it, choose Import Instead.",
                                            ))
                                        }),
                                ),
                        )
                    }),
            )
            .child(buttons)
            .into_any_element()
    }

    fn render_confirm_import(
        &mut self,
        path: std::path::PathBuf,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use crate::import::OnExisting;
        let t = theme(cx).clone();
        // Compute the preview once per file (reading + matching), not every frame.
        if self.import_preview.as_ref().is_none_or(|(p, _)| p != &path) {
            let result = crate::import::read_external_file(&path)
                .and_then(|data| crate::import::plan(&self.store, &data))
                .map_err(|err| format!("{err:#}"));
            self.import_preview = Some((path.clone(), result));
        }
        let Some((_, preview)) = self.import_preview.clone() else {
            return div().into_any_element();
        };
        let plan = match preview {
            Ok(plan) if plan.is_empty() => {
                Err("This backup is empty — there is nothing to import.".to_string())
            }
            other => other,
        };

        let body = div().flex().flex_col().gap(px(10.)).px(px(16.)).child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(icon("file-up", px(20.), t.accent))
                .child(
                    div()
                        .text_xs()
                        .text_color(t.text_muted)
                        .truncate()
                        .child(path.display().to_string()),
                ),
        );
        let (body, buttons) = match &plan {
            Err(message) => (
                body.child(div().text_sm().text_color(t.danger).child(message.clone())),
                div().flex().justify_end().p(px(16.)).child(
                    Button::new("import-invalid-close")
                        .label("Close")
                        .on_click(cx.listener(|this, _, window, cx| this.close_modal(window, cx))),
                ),
            ),
            Ok(plan) => {
                let summary = format!(
                    "{} new tasks · {} new projects · {} new sections · {} labels · {} reminders",
                    plan.new_tasks,
                    plan.new_projects,
                    plan.new_sections,
                    plan.labels,
                    plan.reminders
                );
                let body = body
                    .child(div().text_sm().child(summary))
                    .when(plan.needs_choice(), |d| {
                        let what = if plan.changed_tasks == 0 {
                            format!(
                                "{} task{} in this backup already exist{} in Metis and {} identical.",
                                plan.existing_tasks,
                                if plan.existing_tasks == 1 { "" } else { "s" },
                                if plan.existing_tasks == 1 { "s" } else { "" },
                                if plan.existing_tasks == 1 { "is" } else { "are" }
                            )
                        } else {
                            format!(
                                "{} task{} in this backup already exist{} in Metis — {} differ{} from the backup.",
                                plan.existing_tasks,
                                if plan.existing_tasks == 1 { "" } else { "s" },
                                if plan.existing_tasks == 1 { "s" } else { "" },
                                if plan.existing_tasks == 1 { "it".to_string() } else { format!("{} of them", plan.changed_tasks) },
                                if plan.changed_tasks == 1 { "s" } else { "" }
                            )
                        };
                        d.child(
                            div()
                                .flex()
                                .gap(px(8.))
                                .p(px(10.))
                                .rounded(px(8.))
                                .bg(t.danger.opacity(0.1))
                                .child(icon("triangle-alert", px(16.), t.danger))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .flex_1()
                                        .min_w_0()
                                        .gap(px(4.))
                                        .text_xs()
                                        .child(div().font_weight(FontWeight::BOLD).child(what))
                                        .child(div().text_color(t.text_muted).child(
                                            "Replace updates their title, description, date, priority, labels, pin and completion to match the backup. Skip keeps them as they are and imports only the new tasks.",
                                        )),
                                ),
                        )
                    })
                    .child(div().text_xs().text_color(t.text_muted).child(
                        "Inbox tasks go to your Inbox; matching projects and sections are reused, others are added. Your current data is backed up first, and the file is only read.",
                    ));
                let p1 = path.clone();
                let p2 = path.clone();
                let buttons = div().flex().justify_end().gap(px(8.)).p(px(16.)).child(
                    Button::new("import-cancel")
                        .label("Cancel")
                        .ghost()
                        .on_click(cx.listener(|this, _, window, cx| this.close_modal(window, cx))),
                );
                let buttons = if plan.needs_choice() {
                    buttons
                        .child(
                            Button::new("import-skip")
                                .label(if plan.new_tasks > 0 {
                                    "Skip Existing"
                                } else {
                                    "Skip (nothing new)"
                                })
                                .outline()
                                .disabled(plan.new_tasks == 0 && plan.new_projects == 0)
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.import_external(p1.clone(), OnExisting::Skip, window, cx)
                                })),
                        )
                        .child(
                            Button::new("import-replace")
                                .label("Replace Existing")
                                .danger()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.import_external(
                                        p2.clone(),
                                        OnExisting::Replace,
                                        window,
                                        cx,
                                    )
                                })),
                        )
                } else {
                    buttons.child(Button::new("import-ok").label("Import").primary().on_click(
                        cx.listener(move |this, _, window, cx| {
                            this.import_external(p1.clone(), OnExisting::Skip, window, cx)
                        }),
                    ))
                };
                (body, buttons)
            }
        };
        self.dialog_frame("confirm-import", 500., cx)
            .child(self.dialog_header("Import from Another App", "import-close", cx))
            .child(body)
            .child(buttons)
            .into_any_element()
    }
}

// ----- add dialog menus (edit `quick_draft`) --------------------------------

fn quick_date_menu(clock: crate::settings::ClockFormat) -> Vec<MenuItem> {
    use chrono::{Datelike, Days, Weekday};
    let today = crate::store::today();
    let next = |day: Weekday| {
        let delta = (7 + day.num_days_from_monday() as i64
            - today.weekday().num_days_from_monday() as i64)
            % 7;
        today + Days::new(if delta == 0 { 7 } else { delta as u64 })
    };
    let set = |label: &str, icon_name: &'static str, d: Option<chrono::NaiveDate>| {
        MenuItem::entry(label.to_string(), move |this: &mut Workspace, _, cx| {
            this.quick_draft.due = Some(d);
            if d.is_none() {
                this.quick_draft.due_time = None;
            }
            cx.notify();
        })
        .icon(icon_name, None)
    };
    let mut items = vec![
        MenuItem::Header("Date".into()),
        set("Today", "star", Some(today)),
        set("Tomorrow", "sun", Some(today + Days::new(1))),
        set("This Weekend", "calendar", Some(next(Weekday::Sat))),
        set("Next Week", "calendar-days", Some(next(Weekday::Mon))),
        MenuItem::Separator,
        MenuItem::Header("Time".into()),
    ];
    for (h, m) in [(8, 0), (9, 0), (12, 0), (14, 0), (18, 0), (20, 0)] {
        let tm = chrono::NaiveTime::from_hms_opt(h, m, 0).expect("valid time");
        items.push(
            MenuItem::entry(
                crate::content::format_time(tm, clock),
                move |this: &mut Workspace, _, cx| {
                    this.quick_draft.due_time = Some(tm);
                    if this.quick_draft.due.flatten().is_none() {
                        this.quick_draft.due = Some(Some(crate::store::today()));
                    }
                    cx.notify();
                },
            )
            .icon("clock", None),
        );
    }
    items.push(MenuItem::Separator);
    items.push(set("No Date", "x", None));
    items
}

fn quick_priority_menu(t: &crate::theme::Theme) -> Vec<MenuItem> {
    (1..=4u8)
        .map(|p| {
            let label = match p {
                1 => "Priority 1: High",
                2 => "Priority 2: Medium",
                3 => "Priority 3: Low",
                _ => "Priority 4: None",
            };
            MenuItem::entry(label, move |this: &mut Workspace, _, cx| {
                this.quick_draft.priority = Some(p);
                cx.notify();
            })
            .icon("flag", Some(t.priority_color(p)))
        })
        .collect()
}

fn quick_reminder_menu(current: Option<crate::workspace::ReminderPreset>) -> Vec<MenuItem> {
    use crate::workspace::ReminderPreset;
    let mut items = vec![MenuItem::Header("Reminder".into())];
    for preset in ReminderPreset::ALL {
        items.push(
            MenuItem::entry(preset.label(), move |this: &mut Workspace, _, cx| {
                this.quick_draft.reminder = Some(preset);
                cx.notify();
            })
            .icon("alarm-clock", None)
            .checked(current == Some(preset)),
        );
    }
    items.push(MenuItem::Separator);
    items.push(
        MenuItem::entry("No Reminder", |this: &mut Workspace, _, cx| {
            this.quick_draft.reminder = None;
            cx.notify();
        })
        .icon("x", None),
    );
    items
}

fn quick_deadline_menu() -> Vec<MenuItem> {
    use chrono::Days;
    let today = crate::store::today();
    let set = |label: &str, d: Option<chrono::NaiveDate>| {
        MenuItem::entry(label.to_string(), move |this: &mut Workspace, _, cx| {
            this.quick_draft.deadline = d;
            cx.notify();
        })
        .icon(if d.is_some() { "clock-fading" } else { "x" }, None)
    };
    vec![
        MenuItem::Header("Deadline".into()),
        set("Today", Some(today)),
        set("Tomorrow", Some(today + Days::new(1))),
        set("In One Week", Some(today + Days::new(7))),
        set("In Two Weeks", Some(today + Days::new(14))),
        MenuItem::Separator,
        set("No Deadline", None),
    ]
}
