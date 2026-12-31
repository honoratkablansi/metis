use super::*;

/// A core over a fresh temporary directory. `paths::set` is process-wide,
/// so each test gets its own directories and the lock keeps them apart.
pub(crate) fn core() -> (
    Arc<MetisCore>,
    tempfile::TempDir,
    std::sync::MutexGuard<'static, ()>,
) {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let guard = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let p = |name: &str| dir.path().join(name).display().to_string();
    let core = MetisCore::open(p("data"), p("config"), p("cache")).unwrap();
    // A new database starts with the "Meet Metis" sample project; start empty.
    core.clear_all().unwrap();
    (core, dir, guard)
}

fn add(core: &MetisCore, text: &str) -> i64 {
    core.quick_add(QuickAddRequest {
        text: text.into(),
        description: String::new(),
        project_id: None,
        section_id: None,
        parent_id: None,
        view: None,
        label_id: None,
        priority: None,
        due: None,
        due_time: None,
        deadline: None,
        pinned: false,
        label_ids: Vec::new(),
        reminder_at: None,
    })
    .unwrap()
}

#[test]
fn opens_a_database_with_an_inbox() {
    let (core, dir, _g) = core();
    assert!(dir.path().join("data/metis.db").exists());
    let projects = core.projects(false);
    assert!(
        projects
            .iter()
            .any(|p| p.is_inbox && p.id == core.inbox_id())
    );
    assert_eq!(projects[0].id, core.inbox_id(), "Inbox comes first");
}

#[test]
fn quick_add_parses_like_the_desktop() {
    let (core, _dir, _g) = core();
    let home = core
        .add_project("Home".into(), String::new(), "blue".into(), None)
        .unwrap();
    let id = add(&core, "Pay rent tomorrow 9am p1 #home @bills");
    let t = core.task(id).unwrap().task;
    assert_eq!(t.content, "Pay rent");
    assert_eq!(t.project_id, home);
    assert_eq!(t.priority, 1);
    assert_eq!(
        t.due.as_deref(),
        Some(fmt_date(today() + Days::new(1)).as_str())
    );
    assert_eq!(t.due_time.as_deref(), Some("09:00"));
    assert_eq!(t.label_names, vec!["bills".to_string()]);
}

#[test]
fn quick_add_from_today_defaults_the_due_date() {
    let (core, _dir, _g) = core();
    let id = core
        .quick_add(QuickAddRequest {
            text: "Water plants".into(),
            description: "the big ones".into(),
            project_id: None,
            section_id: None,
            parent_id: None,
            view: Some("today".into()),
            label_id: None,
            priority: None,
            due: None,
            due_time: None,
            deadline: Some("2030-01-02".into()),
            pinned: true,
            label_ids: Vec::new(),
            reminder_at: Some("2030-01-01T08:30".into()),
        })
        .unwrap();
    let d = core.task(id).unwrap();
    assert_eq!(d.task.due, Some(core.today()));
    assert_eq!(d.task.description, "the big ones");
    assert!(d.task.pinned);
    assert_eq!(d.task.deadline.as_deref(), Some("2030-01-02"));
    assert_eq!(d.reminders.len(), 1);
    assert_eq!(d.reminders[0].remind_at, "2030-01-01T08:30");
    assert_eq!(d.task.project_id, core.inbox_id());
}

#[test]
fn empty_task_is_refused() {
    let (core, _dir, _g) = core();
    let err = core
        .quick_add(QuickAddRequest {
            text: "  p1 ".into(),
            description: String::new(),
            project_id: None,
            section_id: None,
            parent_id: None,
            view: None,
            label_id: None,
            priority: None,
            due: None,
            due_time: None,
            deadline: None,
            pinned: false,
            label_ids: Vec::new(),
            reminder_at: None,
        })
        .unwrap_err();
    assert!(err.to_string().contains("needs a name"), "{err}");
}

#[test]
fn today_groups_overdue_first() {
    let (core, _dir, _g) = core();
    let a = add(&core, "late");
    let b = add(&core, "now");
    let yesterday = fmt_date(today() - Days::new(1));
    core.set_due(a, Some(yesterday)).unwrap();
    core.set_due(b, Some(core.today())).unwrap();
    let groups = core.view("today".into());
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].title, "Overdue");
    assert_eq!(groups[0].tasks[0].id, a);
    assert!(groups[0].tasks[0].overdue);
    assert_eq!(groups[1].title, "Today");
    assert_eq!(groups[1].tasks[0].id, b);
    let counts = core.view_counts();
    let today_count = counts.iter().find(|c| c.view == "today").unwrap();
    assert_eq!(today_count.count, 2);
    assert_eq!(core.overdue_count(), 1);
}

#[test]
fn scheduled_groups_by_day() {
    let (core, _dir, _g) = core();
    let a = add(&core, "a");
    let b = add(&core, "b");
    let c = add(&core, "c");
    let d2 = fmt_date(today() + Days::new(2));
    let d9 = fmt_date(today() + Days::new(9));
    core.set_due(a, Some(d2.clone())).unwrap();
    core.set_due(b, Some(d9.clone())).unwrap();
    core.set_due(c, Some(d2.clone())).unwrap();
    let groups = core.view("scheduled".into());
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].date.as_deref(), Some(d2.as_str()));
    assert_eq!(groups[0].tasks.len(), 2);
    assert_eq!(groups[1].date.as_deref(), Some(d9.as_str()));
    let strip = core.due_counts(core.today(), 14).unwrap();
    assert_eq!(strip[2].count, 2);
    assert_eq!(strip[9].count, 1);
}

#[test]
fn project_view_lists_sections_in_order() {
    let (core, _dir, _g) = core();
    let p = core
        .add_project("Work".into(), "💼".into(), "red".into(), None)
        .unwrap();
    let s1 = core.add_section(p, "Doing".into()).unwrap();
    let _s2 = core.add_section(p, "Done".into()).unwrap();
    let t = core
        .quick_add(QuickAddRequest {
            text: "Write report".into(),
            description: String::new(),
            project_id: Some(p),
            section_id: Some(s1),
            parent_id: None,
            view: None,
            label_id: None,
            priority: None,
            due: None,
            due_time: None,
            deadline: None,
            pinned: false,
            label_ids: Vec::new(),
            reminder_at: None,
        })
        .unwrap();
    let groups = core.project_view(p, false);
    assert_eq!(groups.len(), 3);
    assert_eq!(groups[0].title, "");
    assert_eq!(groups[1].title, "Doing");
    assert_eq!(groups[1].tasks[0].id, t);
    assert_eq!(groups[2].title, "Done");
    core.rename_section(s1, "In progress".into()).unwrap();
    assert_eq!(core.sections(p)[0].name, "In progress");
    core.delete_section(s1).unwrap();
    assert!(
        core.task(t).is_none(),
        "deleting a section deletes its tasks"
    );
}

#[test]
fn subtasks_follow_their_parent() {
    let (core, _dir, _g) = core();
    let parent = add(&core, "Trip");
    let child = core
        .quick_add(QuickAddRequest {
            text: "Book hotel".into(),
            description: String::new(),
            project_id: None,
            section_id: None,
            parent_id: Some(parent),
            view: None,
            label_id: None,
            priority: None,
            due: None,
            due_time: None,
            deadline: None,
            pinned: false,
            label_ids: Vec::new(),
            reminder_at: None,
        })
        .unwrap();
    let d = core.task(parent).unwrap();
    assert_eq!(d.subtasks.len(), 1);
    assert_eq!(d.task.subtask_count, 1);
    core.set_checked(child, true).unwrap();
    assert_eq!(core.task(parent).unwrap().task.subtask_done, 1);
    assert_eq!(
        core.task(child).unwrap().parent_content.as_deref(),
        Some("Trip")
    );
}

#[test]
fn update_task_edits_every_field() {
    let (core, _dir, _g) = core();
    let id = add(&core, "Draft");
    let p = core
        .add_project("Side".into(), String::new(), "green".into(), None)
        .unwrap();
    let l = core.add_label("deep".into()).unwrap();
    core.update_task(TaskEdit {
        id,
        content: "Final".into(),
        description: "notes".into(),
        priority: 2,
        due: Some("2031-05-06".into()),
        due_time: Some("14:15".into()),
        deadline: Some("2031-05-07".into()),
        pinned: true,
        project_id: p,
        section_id: None,
        label_ids: vec![l],
    })
    .unwrap();
    let t = core.task(id).unwrap().task;
    assert_eq!(t.content, "Final");
    assert_eq!(t.description, "notes");
    assert_eq!(t.priority, 2);
    assert_eq!(t.due.as_deref(), Some("2031-05-06"));
    assert_eq!(t.due_time.as_deref(), Some("14:15"));
    assert_eq!(t.deadline.as_deref(), Some("2031-05-07"));
    assert!(t.pinned);
    assert_eq!(t.project_id, p);
    assert_eq!(t.label_ids, vec![l]);
    // Clearing the date clears the time too.
    core.set_due(id, None).unwrap();
    let t = core.task(id).unwrap().task;
    assert_eq!((t.due, t.due_time), (None, None));
}

#[test]
fn completed_view_and_stats() {
    let (core, _dir, _g) = core();
    let id = add(&core, "Done thing");
    core.set_checked(id, true).unwrap();
    let groups = core.view("completed".into());
    assert_eq!(groups[0].title, "Today");
    assert_eq!(groups[0].tasks[0].id, id);
    let stats = core.stats(7);
    assert_eq!(stats.completed_today, 1);
    assert_eq!(stats.last_days.len(), 7);
    assert_eq!(stats.last_days[6].count, 1);
}

#[test]
fn projects_can_be_edited_archived_and_deleted() {
    let (core, _dir, _g) = core();
    let p = core
        .add_project("Old".into(), String::new(), "grey".into(), None)
        .unwrap();
    core.update_project(p, "New".into(), "🌱".into(), "green".into(), "desc".into())
        .unwrap();
    let rec = core.project(p).unwrap();
    assert_eq!(
        (rec.name.as_str(), rec.emoji.as_str(), rec.color.as_str()),
        ("New", "🌱", "green")
    );
    assert_eq!(rec.description, "desc");
    core.set_project_favorite(p, true).unwrap();
    assert!(core.project(p).unwrap().is_favorite);
    core.set_project_archived(p, true).unwrap();
    assert!(!core.projects(false).iter().any(|x| x.id == p));
    assert!(core.projects(true).iter().any(|x| x.id == p));
    core.set_view_style(p, true).unwrap();
    assert_eq!(core.project(p).unwrap().view_style, "board");
    core.delete_project(p).unwrap();
    assert!(core.project(p).is_none());
    assert!(
        core.delete_project(core.inbox_id()).is_err(),
        "the Inbox stays"
    );
}

#[test]
fn labels_crud_and_label_view() {
    let (core, _dir, _g) = core();
    let id = add(&core, "Call mum @family");
    let l = core
        .labels()
        .into_iter()
        .find(|l| l.name == "family")
        .unwrap();
    assert_eq!(l.open_count, 1);
    assert_eq!(core.label_view(l.id)[0].tasks[0].id, id);
    core.update_label(l.id, "@home".into(), "red".into())
        .unwrap();
    let l2 = core.labels().into_iter().find(|x| x.id == l.id).unwrap();
    assert_eq!((l2.name.as_str(), l2.color.as_str()), ("home", "red"));
    core.delete_label(l.id).unwrap();
    assert!(core.labels().is_empty());
    assert!(core.task(id).unwrap().task.label_ids.is_empty());
}

#[test]
fn search_finds_content_and_labels() {
    let (core, _dir, _g) = core();
    let a = add(&core, "Buy milk");
    let b = add(&core, "Groceries @milk-run");
    let _c = add(&core, "Something else");
    let hits: Vec<i64> = core.search("milk".into()).iter().map(|t| t.id).collect();
    assert_eq!(hits.len(), 2);
    assert!(hits.contains(&a) && hits.contains(&b));
    assert!(core.search("  ".into()).is_empty());
}

#[test]
fn reminders_fire_once() {
    let (core, _dir, _g) = core();
    let id = add(&core, "Stand up");
    core.add_reminder(id, "2030-01-01T09:00".into()).unwrap();
    assert_eq!(
        core.next_reminder_at("2030-01-01T08:00".into())
            .unwrap()
            .as_deref(),
        Some("2030-01-01T09:00")
    );
    assert!(
        core.due_reminders("2030-01-01T08:59".into())
            .unwrap()
            .is_empty()
    );
    let due = core.due_reminders("2030-01-01T09:00".into()).unwrap();
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].title, "Stand up");
    assert_eq!(due[0].at, "2030-01-01T09:00");
    core.mark_reminder_fired(due[0].clone()).unwrap();
    assert!(
        core.due_reminders("2030-01-01T09:05".into())
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        core.next_reminder_at("2030-01-01T08:00".into()).unwrap(),
        None
    );
}

#[test]
fn automatic_reminders_follow_the_due_time() {
    let (core, _dir, _g) = core();
    let mut s = core.settings();
    s.automatic_reminders_enabled = true;
    s.automatic_reminders = 1; // 10 minutes before
    core.update_settings(s).unwrap();
    let id = add(&core, "Meeting");
    core.update_task(TaskEdit {
        id,
        content: "Meeting".into(),
        description: String::new(),
        priority: 4,
        due: Some("2030-03-04".into()),
        due_time: Some("10:00".into()),
        deadline: None,
        pinned: false,
        project_id: core.inbox_id(),
        section_id: None,
        label_ids: Vec::new(),
    })
    .unwrap();
    assert_eq!(
        core.next_reminder_at("2030-03-04T00:00".into())
            .unwrap()
            .as_deref(),
        Some("2030-03-04T09:50")
    );
    let due = core.due_reminders("2030-03-04T09:51".into()).unwrap();
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].reminder_id, None);
    assert_eq!(due[0].due.as_deref(), Some("2030-03-04T10:00"));
    core.mark_reminder_fired(due[0].clone()).unwrap();
    assert!(
        core.due_reminders("2030-03-04T09:55".into())
            .unwrap()
            .is_empty()
    );
}

#[test]
fn habits_week_ticks_and_streaks() {
    let (core, _dir, _g) = core();
    let id = core
        .add_habit(HabitDraftRecord {
            name: "Run".into(),
            emoji: "🏃".into(),
            color: "green".into(),
            weekly_target: 1,
            project_id: None,
        })
        .unwrap();
    let week = core.habit_week(0);
    assert_eq!(week.days.len(), 7);
    assert_eq!(week.total, 1);
    assert!(core.toggle_habit_day(id, core.today()).unwrap());
    let week = core.habit_week(0);
    let row = &week.habits[0];
    assert_eq!(row.count, 1);
    assert!(row.met);
    assert_eq!(row.streak, 1);
    assert_eq!(week.on_track, 1);
    let tomorrow = fmt_date(today() + Days::new(1));
    assert!(
        core.toggle_habit_day(id, tomorrow).is_err(),
        "no ticking the future"
    );
    let last = core.habit_week(-1);
    assert_eq!(last.habits[0].count, 0);
    core.update_habit(
        id,
        HabitDraftRecord {
            name: "Run far".into(),
            emoji: "🏃".into(),
            color: "blue".into(),
            weekly_target: 9,
            project_id: None,
        },
    )
    .unwrap();
    assert_eq!(
        core.habit(id).unwrap().weekly_target,
        7,
        "target is clamped"
    );
    core.set_habit_archived(id, true).unwrap();
    assert_eq!(core.habit_week(0).total, 0);
    core.delete_habit(id).unwrap();
    assert!(core.habit(id).is_none());
}

#[test]
fn backup_round_trips() {
    let (core, _dir, _g) = core();
    add(&core, "Keep me #Inbox @tag");
    let json = core.export_backup().unwrap();
    core.clear_all().unwrap();
    assert_eq!(core.view("all-items".into()).len(), 0);
    core.import_backup(json).unwrap();
    let all = core.view("all-items".into());
    assert_eq!(all[0].tasks[0].content, "Keep me");
    assert!(core.import_backup("{}".into()).is_err());
    assert!(core.import_backup("nope".into()).is_err());
}

#[test]
fn settings_round_trip_through_the_file() {
    let (core, dir, _g) = core();
    let mut s = core.settings();
    assert_eq!(s.style_set, "Mono");
    s.style_set = "Electric".into();
    s.start_week = "Sunday".into();
    s.clock_format = "H12".into();
    s.default_priority = 9;
    core.update_settings(s).unwrap();
    let s = core.settings();
    assert_eq!(s.style_set, "Electric");
    assert_eq!(s.start_week, "Sunday");
    assert_eq!(s.clock_format, "H12");
    assert_eq!(s.default_priority, 4);
    assert!(dir.path().join("config/settings.json").exists());
    let mut bad = core.settings();
    bad.style_set = "Neon".into();
    assert!(core.update_settings(bad).is_err());
}

#[test]
fn parse_preview_without_a_store() {
    let p = parse_quick_add("Lunch fri 12pm p2 #Food @friends".into(), true);
    assert_eq!(p.content, "Lunch");
    assert_eq!(p.priority, Some(2));
    assert_eq!(p.due_time.as_deref(), Some("12:00"));
    assert_eq!(p.project.as_deref(), Some("Food"));
    assert_eq!(p.labels, vec!["friends".to_string()]);
    assert!(p.due.is_some());
}

#[test]
fn verify_proof_rejects_garbage_offline() {
    let (core, _dir, _g) = core();
    let r = core.verify_proof(b"{\"not\":\"a proof\"}".to_vec(), true);
    assert_eq!(r.code, 1, "{}", r.message);
    assert!(!r.message.is_empty());
}

#[test]
fn verify_proof_accepts_an_exported_proof_offline() {
    let (core, _dir, _g) = core();
    let id = add(&core, "Ship v1");
    let proof = {
        let mut g = core.lock();
        let pending = metis_core::notary::prepare_on(
            &mut g.store,
            metis_core::notary::Target::Task(id),
            "preview",
            "",
        )
        .unwrap();
        let n = g.store.notarization(pending.id).unwrap().clone();
        serde_json::to_vec(&metis_core::notary::export_proof(&n)).unwrap()
    };
    let r = core.verify_proof(proof, true);
    assert_eq!(r.code, 0, "{}", r.message);
    assert!(r.message.contains("Ship v1"), "{}", r.message);
}

#[test]
fn sub_projects_attachments_and_view_settings() {
    let (core, _dir, _g) = core();
    let parent = core
        .add_project("Home".into(), String::new(), "red".into(), None)
        .unwrap();
    let child = core
        .add_project("Garden".into(), String::new(), "green".into(), Some(parent))
        .unwrap();
    assert_eq!(core.project(child).unwrap().parent_id, Some(parent));
    assert!(core.set_project_parent(parent, Some(child)).is_err());
    core.set_project_parent(child, None).unwrap();
    assert_eq!(core.project(child).unwrap().parent_id, None);

    let id = add(&core, "With a file");
    let a = core
        .add_attachment(id, "content://docs/receipt.pdf".into())
        .unwrap();
    let d = core.task(id).unwrap();
    assert_eq!(d.attachments.len(), 1);
    assert_eq!(d.attachments[0].path, "content://docs/receipt.pdf");
    core.delete_attachment(a).unwrap();
    assert!(core.task(id).unwrap().attachments.is_empty());

    let mut s = core.settings();
    s.views_visible = vec!["today".into(), "nonsense".into(), "pinboard".into()];
    s.complete_with_undo = true;
    s.backup_max_count = 0;
    core.update_settings(s).unwrap();
    let s = core.settings();
    assert_eq!(
        s.views_visible,
        vec!["today".to_string(), "pinboard".to_string()]
    );
    assert!(s.complete_with_undo);
    assert_eq!(s.backup_max_count, 1);
}

#[test]
fn version_is_set() {
    assert!(!metis_version().is_empty());
    assert_eq!(auto_reminder_choices().len(), AUTO_REMINDER_CHOICES.len());
}

// ----- teams (A2) -----

/// A vault in memory, standing in for the Android Keystore.
#[derive(Default)]
struct TestVault(Mutex<std::collections::HashMap<String, String>>);

impl SecretVault for TestVault {
    fn get(&self, account: String) -> Option<String> {
        self.0.lock().unwrap().get(&account).cloned()
    }
    fn set(&self, account: String, value: String) -> bool {
        self.0.lock().unwrap().insert(account, value);
        true
    }
}

/// The member's key store (core side).
#[derive(Default)]
struct MemKeys(Mutex<Option<metis_core::team::keystore::StoredKeys>>);

impl metis_core::team::keystore::KeyStore for MemKeys {
    fn load(&self) -> anyhow::Result<Option<metis_core::team::keystore::StoredKeys>> {
        Ok(self.0.lock().unwrap().clone())
    }
    fn save(&self, keys: &metis_core::team::keystore::StoredKeys) -> anyhow::Result<()> {
        *self.0.lock().unwrap() = Some(keys.clone());
        Ok(())
    }
}

fn start_relay(dir: &std::path::Path) -> String {
    let server = Arc::new(tiny_http::Server::http("127.0.0.1:0").unwrap());
    let port = server.server_addr().to_ip().unwrap().port();
    let relay = Arc::new(metis_core::team::relay::Relay::open(&dir.join("relay.db")).unwrap());
    std::thread::spawn(move || relay.serve_on(server));
    format!("http://127.0.0.1:{port}")
}

#[test]
fn teams_lead_on_android_member_elsewhere() {
    use metis_core::team::session::{self as ts, Invite, Session};
    let (core, dir, _g) = core();
    set_secret_vault(Arc::new(TestVault::default()));
    let base = start_relay(dir.path());

    // Identity: once only, a 24-word phrase.
    assert!(core.team_identity().is_none());
    let phrase = core.create_team_identity("Lea".into()).unwrap();
    assert_eq!(phrase.split_whitespace().count(), 24);
    assert_eq!(core.team_identity().unwrap().name, "Lea");
    assert!(core.create_team_identity("Again".into()).is_err());

    // Share a project with a task through the relay.
    let p = core
        .add_project("Launch".into(), String::new(), "blue".into(), None)
        .unwrap();
    let spec = core
        .quick_add(QuickAddRequest {
            text: "Write the spec".into(),
            description: String::new(),
            project_id: Some(p),
            section_id: None,
            parent_id: None,
            view: None,
            label_id: None,
            priority: None,
            due: None,
            due_time: None,
            deadline: None,
            pinned: false,
            label_ids: Vec::new(),
            reminder_at: None,
        })
        .unwrap();
    let team = core.create_team(p, base.clone()).unwrap();
    assert_eq!(core.team_of_project(p).unwrap().id, team);
    assert_eq!(core.teams().unwrap()[0].carrier, base);
    let v = core.team_view(team).unwrap();
    assert!(v.i_am_lead);
    assert_eq!(v.tasks.len(), 1, "the task was published");
    assert_eq!(v.tasks[0].item_id, Some(spec));

    // A member joins with the invite (from another device: core API).
    let invite: Invite =
        Invite::from_json(&serde_json::from_str(&core.team_invite(team).unwrap()).unwrap())
            .unwrap();
    let keys = MemKeys::default();
    let max = metis_core::team::Identity::restore(
        &metis_core::team::identity::IdentityRoot::generate()
            .unwrap()
            .phrase(),
        0,
        &keys,
    )
    .unwrap();
    let mut ms = metis_core::store::Store::open(rusqlite_mem()).unwrap();
    let mteam = ts::join(&mut ms, &max, "Max", &invite).unwrap();
    let msync = |ms: &mut metis_core::store::Store| {
        let row = ms.team(mteam).unwrap().unwrap();
        let facts = ts::local_facts(ms, &row).unwrap();
        let mut c = ts::carrier_for(ms, &row, &max).unwrap();
        Session::open(ms, mteam, &max)
            .unwrap()
            .sync(c.as_mut(), &facts)
            .unwrap()
    };
    msync(&mut ms);

    // The lead sees the request and accepts.
    let out = core.sync_team(team).unwrap();
    assert_eq!(out.join_requests.len(), 1);
    assert_eq!(out.join_requests[0].name, "Max");
    core.team_accept(team, out.join_requests[0].id.clone())
        .unwrap();
    let people = core.team_view(team).unwrap().people;
    assert!(people.iter().any(|x| x.name == "Max" && x.role == "member"));

    // The member now reads the task, takes it and comments.
    let synced = msync(&mut ms);
    let task = synced
        .view
        .tasks
        .values()
        .next()
        .expect("member sees the task")
        .uuid
        .clone();
    Session::open(&mut ms, mteam, &max)
        .unwrap()
        .commit(&task)
        .unwrap();
    Session::open(&mut ms, mteam, &max)
        .unwrap()
        .comment(&task, "On it", None)
        .unwrap();
    msync(&mut ms);

    core.sync_team(team).unwrap();
    let t = core.team_task(spec).unwrap();
    assert_eq!(t.committed.as_deref(), Some("Max"));
    assert!(!t.committed_is_me);
    let thread = core.team_thread(spec);
    assert!(
        thread
            .iter()
            .any(|f| f.text == "commented: On it" && f.author == "Max"),
        "{thread:?}"
    );

    // The lead sets a status and comments from Android.
    core.team_set_status(spec, "blocked".into(), Some("waiting for legal".into()))
        .unwrap();
    core.team_comment(spec, "Thanks!".into()).unwrap();
    let t = core.team_task(spec).unwrap();
    assert_eq!(t.status, "blocked");
    assert!(
        core.team_thread(spec)
            .iter()
            .any(|f| f.text == "commented: Thanks!" && f.author_is_me)
    );
    assert!(core.team_comment(spec, "  ".into()).is_err());

    // Habit weeks: shared and vouched for.
    let h = core
        .add_habit(HabitDraftRecord {
            name: "Run".into(),
            emoji: String::new(),
            color: "green".into(),
            weekly_target: 1,
            project_id: Some(p),
        })
        .unwrap();
    core.toggle_habit_day(h, core.today()).unwrap();
    let week = core.habit_week(0).start;
    core.share_habit_week(h, week).unwrap();
    let shared = core
        .team_view(team)
        .unwrap()
        .feed
        .into_iter()
        .find(|f| f.kind == "habit.week")
        .unwrap();
    assert_eq!(shared.text, "shared Run: 1/1 this week");
    msync(&mut ms);
    let week_id = shared.id.clone();
    Session::open(&mut ms, mteam, &max)
        .unwrap()
        .append(
            &metis_core::team::event::Body::HabitVouch {
                week: week_id,
                met: true,
            },
            None,
        )
        .unwrap();
    msync(&mut ms);
    core.sync_team(team).unwrap();
    let shared = core
        .team_view(team)
        .unwrap()
        .feed
        .into_iter()
        .find(|f| f.kind == "habit.week")
        .unwrap();
    assert_eq!((shared.vouched, shared.doubted), (1, 0));

    // Removing a member.
    let max_id = core
        .team_view(team)
        .unwrap()
        .people
        .into_iter()
        .find(|x| x.name == "Max")
        .unwrap()
        .id;
    core.team_remove(team, max_id).unwrap();
    assert!(
        core.team_view(team)
            .unwrap()
            .people
            .iter()
            .any(|x| x.name == "Max" && x.role == "removed")
    );
}

fn rusqlite_mem() -> rusqlite::Connection {
    rusqlite::Connection::open_in_memory().unwrap()
}
