//! Remote Git TODO sync in the desktop app (`doc/GIT-SYNC.md`, phase G2):
//! - Preferences → Accounts → Git TODO Sync (global registry of Git repos,
//!   default sync schedule with Daily 00:00 as default, keyring token storage).
//! - Project header Git sync pill (`↓N ↑1`, Pull All, Push Now, switch single
//!   Push Target, link/unlink repos).
//! - Background scheduler loop: waits 5 s after launch (after daily backup),
//!   then checks every 60 s for sources due per `git_sync::schedule::is_due`
//!   (handles live 00:00 daily sync, missed-midnight catch-up, and periodic
//!   intervals). Makes zero network calls unless a source is configured & linked.

use std::time::Duration;

use gpui::{AnyElement, Context, Entity, FontWeight, SharedString, Window, div, prelude::*, px};
use gpui_component::Disableable as _;
use gpui_component::Sizable as _;
use gpui_component::button::{Button, ButtonVariants as _};
use gpui_component::input::{Input, InputState};

use crate::git_sync::db::{
    GitSource, NewGitSource, Provider, PullMode, PushPolicy, ScheduleKind, SectionMode,
};
use crate::git_sync::schedule::{self, SyncSchedule};
use crate::git_sync::{self, db, transport};
use crate::preferences::anchored_combo;
use crate::settings::Settings;
use crate::store::{Id, Store, now};
use crate::ui::{MenuItem, group, icon, pref_row, switch, theme};
use crate::workspace::{Modal, PrefPage, View, Workspace};

/// Startup grace delay before the first automatic schedule check (lets Metis
/// open instantly and finish its daily safety backup first).
const STARTUP_DELAY: Duration = Duration::from_secs(5);
/// How often the background scheduler checks if any source is due.
const CHECK_EVERY: Duration = Duration::from_secs(60);

const SCHEDULE_PRESETS: [(&str, SyncSchedule); 7] = [
    ("Daily at 00:00 (default)", SyncSchedule::Daily { hour: 0, minute: 0 }),
    ("Daily at 08:00", SyncSchedule::Daily { hour: 8, minute: 0 }),
    ("Every 15 minutes", SyncSchedule::Interval { minutes: 15 }),
    ("Every 30 minutes", SyncSchedule::Interval { minutes: 30 }),
    ("Every 1 hour", SyncSchedule::Interval { minutes: 60 }),
    ("Every 6 hours", SyncSchedule::Interval { minutes: 360 }),
    ("Manual only", SyncSchedule::Manual),
];

pub struct GitSyncInputs {
    pub name: Entity<InputState>,
    pub repo_url: Entity<InputState>,
    pub branch: Entity<InputState>,
    pub path: Entity<InputState>,
    pub token: Entity<InputState>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DraftLinkTarget {
    #[default]
    None,
    NewProject,
    Existing(Id),
}

pub struct GitSyncUi {
    pub busy: bool,
    pub testing: bool,
    /// `None` means inherit the global default schedule (`ScheduleKind::Inherit`).
    pub draft_schedule: Option<SyncSchedule>,
    pub draft_push_policy: PushPolicy,
    pub draft_link: DraftLinkTarget,
    pub draft_can_push: bool,
    pub add_expanded: bool,
    pub inputs: GitSyncInputs,
    ticking: bool,
    debounce_gen: u64,
}

impl GitSyncUi {
    pub fn new(window: &mut Window, cx: &mut Context<Workspace>) -> Self {
        let input = |placeholder: &str, window: &mut Window, cx: &mut Context<Workspace>| {
            let placeholder = placeholder.to_string();
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
        };
        let branch = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder("main");
            s.set_value("main", window, cx);
            s
        });
        let path = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder("TODO.md");
            s.set_value("TODO.md", window, cx);
            s
        });
        let token = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Optional PAT (stored in OS keyring)")
                .masked(true)
        });
        Self {
            busy: false,
            testing: false,
            draft_schedule: None,
            draft_push_policy: PushPolicy::OnSchedule,
            draft_link: DraftLinkTarget::None,
            draft_can_push: false,
            add_expanded: false,
            inputs: GitSyncInputs {
                name: input("Auto from URL", window, cx),
                repo_url: input("https://github.com/owner/repo or git@host:org/repo.git", window, cx),
                branch,
                path,
                token,
            },
            ticking: false,
            debounce_gen: 0,
        }
    }
}

/// Derive a clean short name from a Git repository URL when the user leaves Name blank.
fn derive_repo_name(url: &str) -> String {
    let trimmed = url.trim().trim_end_matches('/').trim_end_matches(".git");
    let tail = trimmed
        .rsplit(['/', ':'])
        .next()
        .unwrap_or("")
        .trim();
    tail.to_string()
}

fn schedule_label(s: SyncSchedule) -> String {
    for (label, preset) in SCHEDULE_PRESETS {
        if preset == s {
            return label.to_string();
        }
    }
    s.format_cli()
}

fn push_policy_label(p: PushPolicy) -> &'static str {
    match p {
        PushPolicy::OnSchedule => "On schedule / manual",
        PushPolicy::Debounced => "Auto after edit (30s)",
        PushPolicy::Manual => "Manual push only",
    }
}

fn schedule_to_db(s: SyncSchedule) -> (ScheduleKind, String, u32) {
    match s {
        SyncSchedule::Manual => (ScheduleKind::Manual, "00:00".into(), 60),
        SyncSchedule::Daily { hour, minute } => {
            (ScheduleKind::Daily, format!("{hour:02}:{minute:02}"), 60)
        }
        SyncSchedule::Interval { minutes } => (ScheduleKind::Interval, "00:00".into(), minutes),
    }
}

impl Workspace {
    /// Start the periodic/daily `00:00` background scheduler loop.
    /// Does zero network I/O when no enabled sources are due.
    pub fn git_sync_start(&mut self, cx: &mut Context<Self>) {
        if self.git_sync.ticking {
            return;
        }
        self.git_sync.ticking = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(STARTUP_DELAY).await;
            loop {
                let keep_going = this
                    .update(cx, |this, cx| {
                        this.git_sync_tick(cx);
                    })
                    .is_ok();
                if !keep_going {
                    break;
                }
                cx.background_executor().timer(CHECK_EVERY).await;
            }
        })
        .detach();
    }

    fn git_sync_tick(&mut self, cx: &mut Context<Self>) {
        if self.git_sync.busy {
            return;
        }
        let default_sched = cx.global::<Settings>().git_sync.default_schedule;
        let Ok(due) = git_sync::due_sources(&self.store, default_sched, now()) else {
            return;
        };
        if due.is_empty() {
            return;
        }
        // Only sync due sources that are actually linked to at least one project.
        let mut project_ids: Vec<Id> = Vec::new();
        for src in &due {
            if let Ok(links) = db::links_for_source(&self.store.conn, src.id) {
                for l in links {
                    if l.enabled && !project_ids.contains(&l.project_id) {
                        project_ids.push(l.project_id);
                    }
                }
            }
        }
        if project_ids.is_empty() {
            return;
        }
        self.git_sync_run_projects(project_ids, true, true, true, cx);
    }

    /// Notify the debounced auto-pusher when a task in `project_id` changes.
    /// Does nothing unless the project has a push target configured with
    /// `PushPolicy::Debounced`.
    pub fn git_sync_note_project_edit(&mut self, project_id: Id, cx: &mut Context<Self>) {
        let Ok(Some(link)) = db::push_link_for_project(&self.store.conn, project_id) else {
            return;
        };
        let Ok(Some(src)) = db::get_source(&self.store.conn, link.source_id) else {
            return;
        };
        if !src.enabled || src.push_policy != PushPolicy::Debounced {
            return;
        }
        self.git_sync.debounce_gen = self.git_sync.debounce_gen.wrapping_add(1);
        let generation = self.git_sync.debounce_gen;
        let delay = Duration::from_secs(src.push_debounce_secs.max(5) as u64);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |this, cx| {
                if this.git_sync.debounce_gen == generation {
                    this.git_sync_run_projects(vec![project_id], false, true, true, cx);
                }
            });
        })
        .detach();
    }

    /// Run pull, push, or full sync for `project_ids` on a background thread
    /// and reload the UI store when finished.
    pub fn git_sync_run_projects(
        &mut self,
        project_ids: Vec<Id>,
        do_pull: bool,
        do_push: bool,
        quiet_if_noop: bool,
        cx: &mut Context<Self>,
    ) {
        if self.git_sync.busy || project_ids.is_empty() {
            return;
        }
        self.git_sync.busy = true;
        cx.notify();

        let task = cx.background_executor().spawn(async move {
            let mut bg_store = Store::open_default()?;
            let mut pulled_new = 0usize;
            let mut pulled_upd = 0usize;
            let mut pushed_changes = 0usize;
            let mut conflicts = 0usize;
            let mut errors: Vec<String> = Vec::new();

            for pid in project_ids {
                let links = match db::links_for_project(&bg_store.conn, pid) {
                    Ok(l) => l,
                    Err(e) => {
                        errors.push(e.to_string());
                        continue;
                    }
                };
                if do_pull {
                    for link in &links {
                        if !link.enabled {
                            continue;
                        }
                        let Ok(Some(src)) = db::get_source(&bg_store.conn, link.source_id) else {
                            continue;
                        };
                        if !src.enabled {
                            continue;
                        }
                        match git_sync::transport_for_source(&src)
                            .and_then(|tr| git_sync::pull_link(&mut bg_store, &src, link, tr.as_ref(), false))
                        {
                            Ok(rep) => {
                                pulled_new += rep.added;
                                pulled_upd += rep.updated;
                            }
                            Err(err) => {
                                let _ = db::record_source_sync(
                                    &bg_store.conn,
                                    src.id,
                                    None,
                                    Some(&err.to_string()),
                                );
                                errors.push(format!("{}: {err}", src.name));
                            }
                        }
                    }
                }
                if do_push
                    && let Some(push_l) = links.iter().find(|l| l.can_push && l.enabled)
                    && let Ok(Some(src)) = db::get_source(&bg_store.conn, push_l.source_id)
                    && src.enabled
                {
                    match git_sync::transport_for_source(&src).and_then(|tr| {
                        git_sync::push_link(&mut bg_store, &src, push_l, tr.as_ref(), None, false)
                    }) {
                        Ok(rep) => {
                            pushed_changes += rep.updated + rep.added + rep.deleted;
                            conflicts += rep.conflicts;
                        }
                        Err(err) => {
                            let _ = db::record_source_sync(
                                &bg_store.conn,
                                src.id,
                                None,
                                Some(&err.to_string()),
                            );
                            errors.push(format!("push {}: {err}", src.name));
                        }
                    }
                }
            }
            Ok::<_, anyhow::Error>((pulled_new, pulled_upd, pushed_changes, conflicts, errors))
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                this.git_sync.busy = false;
                let _ = this.store.reload();
                match res {
                    Ok((new_n, upd_n, push_n, conf_n, errs)) => {
                        if !errs.is_empty() {
                            this.show_message(format!("Git sync error: {}", errs.join("; ")), cx);
                        } else if conf_n > 0 {
                            this.show_message(
                                format!(
                                    "Git sync paused: {conf_n} conflict(s) flagged for review"
                                ),
                                cx,
                            );
                        } else if new_n > 0 || upd_n > 0 || push_n > 0 {
                            let mut parts = Vec::new();
                            if new_n > 0 {
                                parts.push(format!("+{new_n} pulled"));
                            }
                            if upd_n > 0 {
                                parts.push(format!("~{upd_n} updated"));
                            }
                            if push_n > 0 {
                                parts.push(format!("↑{push_n} pushed"));
                            }
                            this.show_message(format!("Git sync: {}", parts.join(", ")), cx);
                        } else if !quiet_if_noop {
                            this.show_message("Git TODOs are up to date".to_string(), cx);
                        }
                    }
                    Err(err) => this.show_error(err.context("Git sync failed"), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ----- Preferences → Accounts → Git TODO Sync ---------------------------

    pub fn git_sync_accounts_subtitle(&self, cx: &Context<Self>) -> String {
        let count = db::list_sources(&self.store.conn)
            .map(|v| v.len())
            .unwrap_or(0);
        let sched = cx.global::<Settings>().git_sync.default_schedule.format_cli();
        match count {
            0 => format!("Auto-pull & push remote TODO.md · default {sched}"),
            1 => format!("1 repository · default {sched}"),
            n => format!("{n} repositories · default {sched}"),
        }
    }

    pub fn prefs_git_sync(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = theme(cx).clone();
        let default_sched = cx.global::<Settings>().git_sync.default_schedule;
        let sources = db::list_sources(&self.store.conn).unwrap_or_default();
        let busy = self.git_sync.busy;

        // 1. Global default schedule picker (Daily 00:00 default).
        let default_row = pref_row(
            "git-default-schedule",
            "Default Sync Schedule",
            Some("Used by repos set to Default · catches up on launch if asleep"),
            anchored_combo(
                &self.anchors,
                "git-default-schedule",
                schedule_label(default_sched),
                cx,
            ),
            cx,
        )
        .cursor_pointer()
        .on_click(cx.listener(move |this, _, window, cx| {
            let items = SCHEDULE_PRESETS
                .iter()
                .map(|&(label, sched)| {
                    MenuItem::entry(label, move |this, window, cx| {
                        this.update_settings(window, cx, |s| {
                            s.git_sync.default_schedule = sched;
                        });
                    })
                    .checked(sched == default_sched)
                })
                .collect();
            this.open_menu_below("git-default-schedule", true, items, window, cx);
        }))
        .into_any_element();

        // 2. Add new Git TODO repository form (expanded automatically when empty,
        //    collapsible behind `+ Add Repository` once ≥1 repo is configured).
        let show_form = sources.is_empty() || self.git_sync.add_expanded;
        let add_group = if !show_form {
            let open_row = pref_row(
                "git-open-add-form",
                "Add Git TODO Repository",
                Some("Connect another GitHub, GitLab, Forgejo, SSH or Duskforge repo"),
                Button::new("git-open-add-btn")
                    .small()
                    .primary()
                    .label("+ Add Repository")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.git_sync.add_expanded = true;
                        cx.notify();
                    })),
                cx,
            )
            .into_any_element();
            group(None, vec![open_row], cx).into_any_element()
        } else {
            let draft_sched = self.git_sync.draft_schedule;
            let draft_push = self.git_sync.draft_push_policy;
            let draft_link = self.git_sync.draft_link;
            let draft_can_push = self.git_sync.draft_can_push;
            let testing = self.git_sync.testing;
            let can_collapse = !sources.is_empty();

            let labeled = |label: &'static str, child: AnyElement| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(div().text_xs().text_color(t.text_muted).child(label))
                    .child(child)
            };

            let inputs_block = div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .p(px(12.))
                .child(labeled(
                    "Repository URL",
                    Input::new(&self.git_sync.inputs.repo_url)
                        .small()
                        .into_any_element(),
                ))
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(labeled(
                                    "Short name",
                                    Input::new(&self.git_sync.inputs.name)
                                        .small()
                                        .into_any_element(),
                                )),
                        )
                        .child(
                            div()
                                .w(px(96.))
                                .child(labeled(
                                    "Branch",
                                    Input::new(&self.git_sync.inputs.branch)
                                        .small()
                                        .into_any_element(),
                                )),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(labeled(
                                    "File or glob",
                                    Input::new(&self.git_sync.inputs.path)
                                        .small()
                                        .into_any_element(),
                                )),
                        ),
                )
                .child(labeled(
                    "Access token (optional · OS keyring)",
                    Input::new(&self.git_sync.inputs.token)
                        .small()
                        .mask_toggle()
                        .into_any_element(),
                ))
                .into_any_element();

            let sched_display = match draft_sched {
                None => format!("Use default ({})", default_sched.format_cli()),
                Some(s) => schedule_label(s),
            };
            let sched_row = pref_row(
                "git-draft-sched",
                "Schedule",
                None,
                anchored_combo(&self.anchors, "git-draft-sched", sched_display, cx),
                cx,
            )
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| {
                let mut items = vec![
                    MenuItem::entry(
                        format!("Use default ({})", default_sched.format_cli()),
                        move |this, _, cx| {
                            this.git_sync.draft_schedule = None;
                            cx.notify();
                        },
                    )
                    .checked(draft_sched.is_none()),
                    MenuItem::Separator,
                ];
                for &(label, sched) in &SCHEDULE_PRESETS {
                    items.push(
                        MenuItem::entry(label, move |this, _, cx| {
                            this.git_sync.draft_schedule = Some(sched);
                            cx.notify();
                        })
                        .checked(draft_sched == Some(sched)),
                    );
                }
                this.open_menu_below("git-draft-sched", true, items, window, cx);
            }))
            .into_any_element();

            let push_row = pref_row(
                "git-draft-push",
                "Push Policy",
                None,
                anchored_combo(
                    &self.anchors,
                    "git-draft-push",
                    push_policy_label(draft_push),
                    cx,
                ),
                cx,
            )
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| {
                let policies = [
                    PushPolicy::OnSchedule,
                    PushPolicy::Debounced,
                    PushPolicy::Manual,
                ];
                let items = policies
                    .into_iter()
                    .map(|p| {
                        MenuItem::entry(push_policy_label(p), move |this, _, cx| {
                            this.git_sync.draft_push_policy = p;
                            cx.notify();
                        })
                        .checked(p == draft_push)
                    })
                    .collect();
                this.open_menu_below("git-draft-push", true, items, window, cx);
            }))
            .into_any_element();

            let link_display = match draft_link {
                DraftLinkTarget::None => "None (add only)".to_string(),
                DraftLinkTarget::NewProject => "Create new project".to_string(),
                DraftLinkTarget::Existing(pid) => self
                    .store
                    .project(pid)
                    .map(|p| p.name.clone())
                    .unwrap_or_else(|| "None (add only)".to_string()),
            };
            let projects_list: Vec<(Id, String)> = self
                .store
                .projects
                .iter()
                .filter(|p| !p.is_inbox && !p.is_archived)
                .map(|p| (p.id, p.name.clone()))
                .collect();
            let link_row = pref_row(
                "git-draft-link",
                "Link to Project",
                Some("Optional — start pulling tasks right away"),
                anchored_combo(&self.anchors, "git-draft-link", link_display, cx),
                cx,
            )
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| {
                let mut items = vec![
                    MenuItem::entry("None (add only)", |this, _, cx| {
                        this.git_sync.draft_link = DraftLinkTarget::None;
                        cx.notify();
                    })
                    .checked(draft_link == DraftLinkTarget::None),
                    MenuItem::entry("+ Create new project", |this, _, cx| {
                        this.git_sync.draft_link = DraftLinkTarget::NewProject;
                        cx.notify();
                    })
                    .checked(draft_link == DraftLinkTarget::NewProject),
                ];
                if !projects_list.is_empty() {
                    items.push(MenuItem::Separator);
                    for (pid, pname) in &projects_list {
                        let pid = *pid;
                        items.push(
                            MenuItem::entry(pname.clone(), move |this, _, cx| {
                                this.git_sync.draft_link = DraftLinkTarget::Existing(pid);
                                cx.notify();
                            })
                            .checked(draft_link == DraftLinkTarget::Existing(pid)),
                        );
                    }
                }
                this.open_menu_below("git-draft-link", true, items, window, cx);
            }))
            .into_any_element();

            let mut form_rows = vec![inputs_block, sched_row, push_row, link_row];

            if draft_link != DraftLinkTarget::None {
                let allow_push_row = pref_row(
                    "git-draft-allow-push",
                    "Allow Push",
                    Some("Set as this project's single Push Target"),
                    switch("git-draft-allow-push-sw", draft_can_push, cx),
                    cx,
                )
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.git_sync.draft_can_push = !draft_can_push;
                    cx.notify();
                }))
                .into_any_element();
                form_rows.push(allow_push_row);
            }

            let actions_row = div()
                .flex()
                .items_center()
                .justify_end()
                .gap(px(8.))
                .px(px(12.))
                .py(px(10.))
                .when(can_collapse, |d| {
                    d.child(
                        Button::new("git-cancel-add")
                            .ghost()
                            .small()
                            .label("Cancel")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.git_sync.add_expanded = false;
                                cx.notify();
                            })),
                    )
                })
                .child(
                    Button::new("git-test-source")
                        .small()
                        .label(if testing { "Testing…" } else { "Test" })
                        .disabled(testing || busy)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.git_sync_test_draft(cx);
                        })),
                )
                .child(
                    Button::new("git-add-source")
                        .primary()
                        .small()
                        .label("Add Repository")
                        .disabled(testing || busy)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.git_sync_submit_add_source(window, cx);
                        })),
                )
                .into_any_element();
            form_rows.push(actions_row);

            group(Some("Add Git TODO Repository"), form_rows, cx).into_any_element()
        };

        // 3. Configured sources list.
        let source_rows: Vec<AnyElement> = if sources.is_empty() {
            vec![
                div()
                    .px(px(12.))
                    .py(px(14.))
                    .text_xs()
                    .text_color(t.text_muted)
                    .child("No remote Git TODO repositories yet. Add one above—you can pull from multiple repos per project and push to at most one.")
                    .into_any_element(),
            ]
        } else {
            sources
                .iter()
                .map(|src| self.render_git_source_row(src, default_sched, busy, cx))
                .collect()
        };

        let mut out = vec![
            group(Some("Schedule"), vec![default_row], cx).into_any_element(),
            add_group,
            group(Some("Configured Repositories"), source_rows, cx).into_any_element(),
        ];

        if !sources.is_empty() {
            let sync_all = pref_row(
                "git-sync-all",
                "Sync Linked Projects Now",
                Some("Pull all linked repos and push each project's single push target"),
                Button::new("git-sync-all-btn")
                    .small()
                    .label(if busy { "Syncing…" } else { "Sync Now" })
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, _, cx| {
                        let pids: Vec<Id> = db::all_links(&this.store.conn)
                            .unwrap_or_default()
                            .into_iter()
                            .map(|l| l.project_id)
                            .fold(Vec::new(), |mut acc, pid| {
                                if !acc.contains(&pid) {
                                    acc.push(pid);
                                }
                                acc
                            });
                        if pids.is_empty() {
                            this.show_message(
                                "Link a Git source to a project first (project ⋮ menu)",
                                cx,
                            );
                        } else {
                            this.git_sync_run_projects(pids, true, true, false, cx);
                        }
                    })),
                cx,
            )
            .into_any_element();
            out.push(group(None, vec![sync_all], cx).into_any_element());
        }

        out
    }

    fn render_git_source_row(
        &self,
        src: &GitSource,
        default_sched: SyncSchedule,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = theme(cx).clone();
        let sid = src.id;
        let sname = src.name.clone();
        let eff = schedule::resolve(src, default_sched);
        let links = db::links_for_source(&self.store.conn, sid).unwrap_or_default();
        let linked_summary = if links.is_empty() {
            "not linked".to_string()
        } else {
            links
                .iter()
                .map(|l| {
                    let pname = self
                        .store
                        .project(l.project_id)
                        .map(|p| p.name.as_str())
                        .unwrap_or("?");
                    if l.can_push {
                        format!("{pname} [Push]")
                    } else {
                        format!("{pname} [Pull]")
                    }
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        let subtitle = format!(
            "{} ({}:{}) · {} · {}",
            src.repo_url,
            src.branch,
            src.path_glob,
            eff.format_cli(),
            linked_summary
        );

        let sched_id: SharedString = format!("git-src-sched-{sid}").into();
        let remove_id: SharedString = format!("git-src-rm-{sid}").into();
        let row_id: SharedString = format!("git-src-row-{sid}").into();

        div()
            .id(row_id)
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(12.))
            .py(px(10.))
            .child(icon("cloud", px(16.), t.text_muted))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(t.text)
                            .child(sname.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(t.text_muted)
                            .truncate()
                            .child(subtitle),
                    )
                    .when_some(src.last_error.clone(), |d, err| {
                        d.child(div().text_xs().text_color(t.danger).truncate().child(err))
                    }),
            )
            .child(
                Button::new(sched_id)
                    .small()
                    .ghost()
                    .label(eff.format_cli())
                    .disabled(busy)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let pos = crate::workspace::click_point(window);
                        let items = SCHEDULE_PRESETS
                            .iter()
                            .map(|&(label, sched)| {
                                MenuItem::entry(label, move |this, _, cx| {
                                    let (k, d, m) = schedule_to_db(sched);
                                    if let Err(err) =
                                        db::update_source_schedule(&this.store.conn, sid, k, &d, m)
                                    {
                                        this.show_error(err, cx);
                                    } else {
                                        cx.notify();
                                    }
                                })
                                .checked(sched == eff)
                            })
                            .collect();
                        this.open_menu(pos, items, cx);
                    })),
            )
            .child(
                Button::new(remove_id)
                    .small()
                    .ghost()
                    .label("Remove")
                    .disabled(busy)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Ok(Some(s)) = db::get_source(&this.store.conn, sid)
                            && let Some(acc) = s.keyring_ref.as_deref()
                        {
                            transport::delete_token(acc);
                        }
                        if let Err(err) = db::remove_source(&this.store.conn, sid) {
                            this.show_error(err, cx);
                        } else {
                            this.show_message(format!("Removed git source “{sname}”"), cx);
                            cx.notify();
                        }
                    })),
            )
            .into_any_element()
    }

    fn git_sync_test_draft(&mut self, cx: &mut Context<Self>) {
        if self.git_sync.testing {
            return;
        }
        let url = self
            .git_sync
            .inputs
            .repo_url
            .read(cx)
            .value()
            .trim()
            .to_string();
        let branch = self
            .git_sync
            .inputs
            .branch
            .read(cx)
            .value()
            .trim()
            .to_string();
        let path = self.git_sync.inputs.path.read(cx).value().trim().to_string();
        let token = self
            .git_sync
            .inputs
            .token
            .read(cx)
            .value()
            .trim()
            .to_string();

        if url.is_empty() {
            self.show_message("Enter a repository URL to test", cx);
            return;
        }
        let resolved = match transport::resolve_provider(&url, Provider::Auto) {
            Ok(r) => r,
            Err(err) => {
                self.show_error(err, cx);
                return;
            }
        };
        let eff_branch = if branch.is_empty() {
            "main".to_string()
        } else {
            branch
        };
        let eff_path = if path.is_empty() {
            "TODO.md".to_string()
        } else {
            path
        };
        let secret = (!token.is_empty()).then_some(token);

        self.git_sync.testing = true;
        cx.notify();

        let task = cx.background_executor().spawn(async move {
            let tr: Box<dyn transport::GitTransport> = match resolved {
                transport::ResolvedProvider::NativeGit {
                    remote_url,
                    is_duskforge,
                } => Box::new(git_sync::native_git::NativeGitTransport::new(
                    0,
                    remote_url,
                    eff_branch,
                    secret,
                    is_duskforge,
                )),
                other => Box::new(transport::ForgeHttpTransport::new(
                    other, eff_branch, secret,
                )),
            };
            let files = tr.list_matching_files(&eff_path)?;
            if files.is_empty() {
                anyhow::bail!("connected, but no files matched “{eff_path}”");
            }
            if files.len() > 1 {
                return Ok::<String, anyhow::Error>(format!(
                    "Connected: {} files match “{eff_path}”",
                    files.len()
                ));
            }
            let first = &files[0];
            match tr.fetch_file(first, None, None)? {
                transport::FetchResult::Updated { content, .. } => {
                    let doc = git_sync::markdown::parse(&content);
                    Ok(format!(
                        "Connected: {first} ({} task(s) found)",
                        doc.tasks.len()
                    ))
                }
                transport::FetchResult::NotModified => Ok(format!("Connected: {first}")),
            }
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                this.git_sync.testing = false;
                match res {
                    Ok(msg) => this.show_message(msg, cx),
                    Err(err) => this.show_error(err.context("Connection test failed"), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn git_sync_submit_add_source(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw_name = self.git_sync.inputs.name.read(cx).value().trim().to_string();
        let url = self
            .git_sync
            .inputs
            .repo_url
            .read(cx)
            .value()
            .trim()
            .to_string();
        let branch = self
            .git_sync
            .inputs
            .branch
            .read(cx)
            .value()
            .trim()
            .to_string();
        let path = self.git_sync.inputs.path.read(cx).value().trim().to_string();
        let token = self
            .git_sync
            .inputs
            .token
            .read(cx)
            .value()
            .trim()
            .to_string();

        if url.is_empty() {
            self.show_message("Enter a repository URL", cx);
            return;
        }
        let name = if raw_name.is_empty() {
            derive_repo_name(&url)
        } else {
            raw_name
        };
        if name.is_empty() {
            self.show_message("Enter a short name for this repository", cx);
            return;
        }
        if let Err(err) = transport::resolve_provider(&url, Provider::Auto) {
            self.show_error(err, cx);
            return;
        }

        let (kind, daily_time, interval_mins) = match self.git_sync.draft_schedule {
            None => (ScheduleKind::Inherit, "00:00".into(), 60),
            Some(s) => schedule_to_db(s),
        };
        let mut new_src = NewGitSource::new(name.clone(), url);
        if !branch.is_empty() {
            new_src.branch = branch;
        }
        if !path.is_empty() {
            new_src.path_glob = path;
        }
        new_src.schedule_kind = kind;
        new_src.daily_time = daily_time;
        new_src.interval_mins = interval_mins;
        new_src.push_policy = self.git_sync.draft_push_policy;

        let link_target = self.git_sync.draft_link;
        let can_push = self.git_sync.draft_can_push;

        match db::add_source(&self.store.conn, &new_src) {
            Ok(id) => {
                if !token.is_empty() {
                    match transport::store_token(id, &token) {
                        Ok(acc) => {
                            let _ = db::set_source_keyring_ref(&self.store.conn, id, Some(&acc));
                        }
                        Err(err) => {
                            self.show_error(
                                err.context("Source added, but token could not be saved to keyring"),
                                cx,
                            );
                        }
                    }
                }

                let linked_project_id = match link_target {
                    DraftLinkTarget::None => None,
                    DraftLinkTarget::NewProject => self
                        .store
                        .add_project(&name, "", "blue")
                        .ok(),
                    DraftLinkTarget::Existing(pid) => Some(pid),
                };
                if let Some(pid) = linked_project_id
                    && let Err(err) = db::link_project(
                        &mut self.store.conn,
                        pid,
                        id,
                        can_push,
                        can_push,
                        PullMode::Mirror,
                        SectionMode::Auto,
                    )
                {
                    self.show_error(err, cx);
                }

                self.git_sync
                    .inputs
                    .name
                    .update(cx, |i, cx| i.set_value("", window, cx));
                self.git_sync
                    .inputs
                    .repo_url
                    .update(cx, |i, cx| i.set_value("", window, cx));
                self.git_sync
                    .inputs
                    .token
                    .update(cx, |i, cx| i.set_value("", window, cx));
                self.git_sync.draft_link = DraftLinkTarget::None;
                self.git_sync.draft_can_push = false;
                self.git_sync.add_expanded = false;

                if let Some(pid) = linked_project_id {
                    self.show_message(format!("Added & linked “{name}” — pulling tasks…"), cx);
                    self.git_sync_run_projects(vec![pid], true, false, false, cx);
                } else {
                    self.show_message(format!("Added Git repository “{name}”"), cx);
                }
                cx.notify();
            }
            Err(err) => self.show_error(err, cx),
        }
    }

    // ----- Project Header Pill & Menu ---------------------------------------

    /// Compact `Git · ↓N ↑1` button shown in the project header when the active
    /// project has at least one linked Git TODO source.
    pub fn render_project_git_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let View::Project(project_id) = self.view else {
            return None;
        };
        let links = db::links_for_project(&self.store.conn, project_id).ok()?;
        if links.is_empty() {
            return None;
        }
        let t = theme(cx).clone();
        let pull_n = links.len();
        let has_push = links.iter().any(|l| l.can_push);
        let conflicts = db::pending_conflicts_for_project(&self.store.conn, project_id).unwrap_or(0);
        let label = if self.git_sync.busy {
            "Syncing…".to_string()
        } else if conflicts > 0 {
            format!("↓{pull_n} · {conflicts} conflict")
        } else if has_push {
            format!("↓{pull_n} ↑1")
        } else {
            format!("↓{pull_n}")
        };
        let fg = if conflicts > 0 { t.danger } else { t.text_muted };

        Some(
            div()
                .id("project-git-pill")
                .flex()
                .items_center()
                .gap(px(5.))
                .h(px(26.))
                .px(px(8.))
                .rounded(px(6.))
                .cursor_pointer()
                .bg(t.panel)
                .border_1()
                .border_color(if conflicts > 0 { t.danger } else { t.border_variant })
                .hover(|s| s.bg(t.element_hover))
                .text_xs()
                .text_color(fg)
                .child(icon("cloud", px(13.), fg))
                .child(label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    let pos = crate::workspace::click_point(window);
                    let items = this.git_project_menu_items(project_id);
                    this.open_menu(pos, items, cx);
                }))
                .into_any_element(),
        )
    }

    /// Menu entries for linking/syncing Git TODO repos on `project_id` (used
    /// both by the project header pill and the project `⋮` menu).
    pub fn git_project_menu_items(&self, project_id: Id) -> Vec<MenuItem> {
        let links = db::links_for_project(&self.store.conn, project_id).unwrap_or_default();
        let all_sources = db::list_sources(&self.store.conn).unwrap_or_default();
        let has_push = links.iter().any(|l| l.can_push);

        let mut items = vec![MenuItem::Header("Git TODO Sync".into())];

        if !links.is_empty() {
            items.push(
                MenuItem::entry("Sync Now (Pull + Push)", move |this, _, cx| {
                    this.git_sync_run_projects(vec![project_id], true, true, false, cx);
                })
                .icon("cloud", None),
            );
            items.push(
                MenuItem::entry("Pull All Linked Repos", move |this, _, cx| {
                    this.git_sync_run_projects(vec![project_id], true, false, false, cx);
                })
                .icon("download", None),
            );
            if has_push {
                items.push(
                    MenuItem::entry("Push to Push Target", move |this, _, cx| {
                        this.git_sync_run_projects(vec![project_id], false, true, false, cx);
                    })
                    .icon("file-up", None),
                );
            }

            items.push(MenuItem::Separator);
            items.push(MenuItem::Header("Linked Sources (click to set Push Target)".into()));
            for link in &links {
                let Some(src) = all_sources.iter().find(|s| s.id == link.source_id) else {
                    continue;
                };
                let sid = src.id;
                let sname = src.name.clone();
                let label = if link.can_push {
                    format!("{} ({}) — Push Target", src.name, src.path_glob)
                } else {
                    format!("{} ({}) — Pull only", src.name, src.path_glob)
                };
                items.push(
                    MenuItem::entry(label, move |this, _, cx| {
                        if let Err(err) =
                            db::set_project_push_target(&mut this.store.conn, project_id, Some(sid))
                        {
                            this.show_error(err, cx);
                        } else {
                            this.show_message(
                                format!("Push target set to “{sname}”"),
                                cx,
                            );
                            cx.notify();
                        }
                    })
                    .checked(link.can_push),
                );
            }
            if has_push {
                items.push(MenuItem::entry(
                    "Clear Push Target (Pull Only)",
                    move |this, _, cx| {
                        let _ = db::set_project_push_target(&mut this.store.conn, project_id, None);
                        this.show_message("Cleared project push target", cx);
                        cx.notify();
                    },
                ));
            }
        }

        // Unlinked sources available to attach to this project.
        let unlinked: Vec<&GitSource> = all_sources
            .iter()
            .filter(|s| !links.iter().any(|l| l.source_id == s.id))
            .collect();
        if !unlinked.is_empty() {
            items.push(MenuItem::Separator);
            items.push(MenuItem::Header("Link Repository to Project".into()));
            for src in unlinked {
                let sid = src.id;
                let sname = src.name.clone();
                items.push(
                    MenuItem::entry(format!("Link “{}” (Pull)", src.name), move |this, _, cx| {
                        if let Err(err) = db::link_project(
                            &mut this.store.conn,
                            project_id,
                            sid,
                            false,
                            false,
                            PullMode::Mirror,
                            SectionMode::Auto,
                        ) {
                            this.show_error(err, cx);
                        } else {
                            this.show_message(format!("Linked “{sname}” (pull-only)"), cx);
                            cx.notify();
                        }
                    })
                    .icon("plus", None),
                );
            }
        }

        items.push(MenuItem::Separator);
        items.push(
            MenuItem::entry("Manage Git Sources…", |this, window, cx| {
                this.open_modal(Modal::Preferences(PrefPage::GitSync), window, cx);
            })
            .icon("settings", None),
        );
        items
    }

    /// Git provenance & inline conflict resolver shown in the sliding Task Details panel.
    pub fn render_item_git_section(&self, item_id: Id, cx: &mut Context<Self>) -> Option<AnyElement> {
        let prov = db::item_provenance(&self.store.conn, item_id).ok()??;
        let t = theme(cx).clone();
        let role = if prov.can_push {
            "Pull & Push"
        } else {
            "Pull only"
        };
        let loc = match prov.map.base_line {
            Some(line) => format!("{} · {}#L{}", prov.source_name, prov.rel_path, line + 1),
            None => format!("{} · {}", prov.source_name, prov.rel_path),
        };
        let is_conflict = prov.map.conflict_state.as_deref() == Some("pending");
        let remote_title = prov
            .map
            .remote_title
            .clone()
            .unwrap_or_else(|| prov.map.base_title.clone());
        let remote_state = if prov.map.remote_checked.unwrap_or(prov.map.base_checked) {
            "Completed"
        } else {
            "Open"
        };

        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .pt(px(12.))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.text_muted)
                        .child("Git Source"),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .p(px(10.))
                        .rounded(px(8.))
                        .bg(t.panel)
                        .border_1()
                        .border_color(if is_conflict { t.danger } else { t.border_variant })
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .min_w_0()
                                        .child(icon("cloud", px(13.), t.text_muted))
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(t.text)
                                                .truncate()
                                                .child(loc),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(t.text_muted)
                                        .flex_shrink_0()
                                        .child(role),
                                ),
                        )
                        .when(is_conflict, |d| {
                            d.child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.))
                                    .pt(px(4.))
                                    .border_t_1()
                                    .border_color(t.border_variant)
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(t.danger)
                                            .child("Conflict — changed both locally and in Git"),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(t.text_muted)
                                            .child(format!("Remote ({remote_state}): {remote_title}")),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .gap(px(6.))
                                            .child(
                                                Button::new("git-conflict-mine")
                                                    .small()
                                                    .primary()
                                                    .label("Keep Mine")
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        match git_sync::resolve_item_conflict(
                                                            &mut this.store,
                                                            item_id,
                                                            true,
                                                        ) {
                                                            Ok(()) => {
                                                                this.show_message(
                                                                    "Kept local version — ready to push",
                                                                    cx,
                                                                );
                                                                cx.notify();
                                                            }
                                                            Err(err) => this.show_error(err, cx),
                                                        }
                                                    })),
                                            )
                                            .child(
                                                Button::new("git-conflict-remote")
                                                    .small()
                                                    .label("Keep Remote")
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        match git_sync::resolve_item_conflict(
                                                            &mut this.store,
                                                            item_id,
                                                            false,
                                                        ) {
                                                            Ok(()) => {
                                                                this.show_message(
                                                                    "Adopted remote version",
                                                                    cx,
                                                                );
                                                                cx.notify();
                                                            }
                                                            Err(err) => this.show_error(err, cx),
                                                        }
                                                    })),
                                            ),
                                    ),
                            )
                        }),
                )
                .into_any_element(),
        )
    }
}
