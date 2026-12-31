//! `metis git …` command-line interface (`doc/GIT-SYNC.md` §9.2).

use std::io::Read as _;

use anyhow::{Result, anyhow, bail};

use crate::git_sync::db::{
    ConflictPolicy, NewGitSource, Provider, PullMode, PushPolicy, RemoteDeletePolicy,
    ScheduleKind, SectionMode,
};
use crate::git_sync::schedule::{self, SyncSchedule};
use crate::git_sync::{db, due_sources, pull_link, push_project, sync_project_with, transport, transport_for_source};
use crate::settings::Settings;
use crate::store::{Id, Store, now};

pub const HELP: &str = "\
  metis git source add <name> <url> [--provider auto|github|gitlab|forgejo|raw]
        [--branch main] [--push-branch <branch>] [--path TODO.md]
        [--schedule daily:00:00|every:15m|manual]
        [--push-policy on-schedule|debounced|manual] [--token-stdin]
                                              register a remote git TODO repository
  metis git source list                       list configured git TODO sources
  metis git source schedule <name> <spec>     change sync schedule (daily:00:00, every:15m, manual)
  metis git source remove <name>              remove a git TODO source
  metis git link <project> <source> [--push] [--replace-push]
        [--pull-mode mirror|append] [--sections auto|prefix|single|merge]
                                              link a git source to a project (N pull, ≤1 push)
  metis git set-push <project> <source|none>  switch or clear a project's single push target
  metis git unlink <project> <source>         unlink a git source from a project
  metis git pull [project|source] [--dry-run] pull remote TODO changes into Metis
  metis git push <project> [--dry-run] [-m <msg>]
                                              push local changes to the project's push target
  metis git sync [project] [--due-only] [--dry-run]
                                              pull all linked sources and push each project's push target
  metis git status [project]                  show linked sources, schedules and sync status
";

pub fn run(args: &[String]) -> i32 {
    let mut store = match Store::open_default() {
        Ok(s) => s,
        Err(err) => {
            eprintln!("metis: cannot open {}: {err:#}", Store::db_path().display());
            return 1;
        }
    };
    let settings = Settings::load();
    match run_on(&mut store, args, settings.git_sync.default_schedule) {
        Ok(out) => {
            print!("{out}");
            0
        }
        Err(err) => {
            eprintln!("metis git: {err:#}");
            2
        }
    }
}

fn flag<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
}

fn has_flag(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

fn positional<'a>(args: &'a [String], value_flags: &[&str]) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut skip = false;
    for a in args {
        if skip {
            skip = false;
        } else if value_flags.contains(&a.as_str()) {
            skip = true;
        } else if a.starts_with('-') {
            // boolean flag
        } else {
            out.push(a.as_str());
        }
    }
    out
}

fn find_project(store: &Store, key: &str) -> Result<Id> {
    if let Ok(id) = key.parse::<Id>()
        && store.project(id).is_some()
    {
        return Ok(id);
    }
    let matches: Vec<_> = store
        .projects
        .iter()
        .filter(|p| {
            p.name.eq_ignore_ascii_case(key.trim())
                || (p.is_inbox && key.trim().eq_ignore_ascii_case("inbox"))
        })
        .collect();
    match matches.as_slice() {
        [p] => Ok(p.id),
        [] => bail!("no project named “{key}”"),
        many => bail!(
            "“{key}” matches several projects, use an id: {}",
            many.iter()
                .map(|p| format!("{} ({})", p.id, p.name))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

fn project_name(store: &Store, id: Id) -> String {
    store
        .project(id)
        .map(|p| {
            if p.is_inbox {
                "Inbox".into()
            } else {
                p.name.clone()
            }
        })
        .unwrap_or_else(|| format!("#{id}"))
}

fn apply_schedule_spec(spec: &str) -> Result<(ScheduleKind, String, u32)> {
    if spec.trim().eq_ignore_ascii_case("inherit") {
        return Ok((ScheduleKind::Inherit, "00:00".into(), 60));
    }
    match schedule::parse_schedule(spec)? {
        SyncSchedule::Manual => Ok((ScheduleKind::Manual, "00:00".into(), 60)),
        SyncSchedule::Daily { hour, minute } => {
            Ok((ScheduleKind::Daily, format!("{hour:02}:{minute:02}"), 60))
        }
        SyncSchedule::Interval { minutes } => Ok((ScheduleKind::Interval, "00:00".into(), minutes)),
    }
}

pub fn run_on(store: &mut Store, args: &[String], global_default: SyncSchedule) -> Result<String> {
    let (cmd, rest) = args
        .split_first()
        .ok_or_else(|| anyhow!("missing subcommand\n\n{HELP}"))?;
    match cmd.as_str() {
        "-h" | "--help" | "help" => Ok(HELP.to_string()),
        "source" => run_source(store, rest, global_default),
        "link" => run_link(store, rest),
        "set-push" => run_set_push(store, rest),
        "unlink" => run_unlink(store, rest),
        "pull" => run_pull(store, rest),
        "push" => run_push(store, rest),
        "sync" => run_sync(store, rest, global_default),
        "status" => run_status(store, rest, global_default),
        other => bail!("unknown git command “{other}”\n\n{HELP}"),
    }
}

fn run_source(store: &mut Store, args: &[String], global_default: SyncSchedule) -> Result<String> {
    let (sub, rest) = args
        .split_first()
        .ok_or_else(|| anyhow!("usage: metis git source <add|list|schedule|remove> …"))?;
    match sub.as_str() {
        "add" => {
            let vflags = [
                "--provider",
                "--branch",
                "--push-branch",
                "--path",
                "--schedule",
                "--push-policy",
                "--conflict",
                "--on-remote-delete",
                "--author-name",
                "--author-email",
                "--commit-template",
            ];
            let pos = positional(rest, &vflags);
            if pos.len() < 2 {
                bail!("usage: metis git source add <name> <url> [options]");
            }
            let mut src = NewGitSource::new(pos[0], pos[1]);
            if let Some(p) = flag(rest, "--provider") {
                src.provider = Provider::parse(p)?;
            }
            if let Some(b) = flag(rest, "--branch") {
                src.branch = b.to_string();
            }
            if let Some(pb) = flag(rest, "--push-branch") {
                src.push_branch = Some(pb.to_string());
            }
            if let Some(path) = flag(rest, "--path") {
                src.path_glob = path.to_string();
            }
            if let Some(sched) = flag(rest, "--schedule") {
                let (kind, daily, mins) = apply_schedule_spec(sched)?;
                src.schedule_kind = kind;
                src.daily_time = daily;
                src.interval_mins = mins;
            }
            if let Some(pp) = flag(rest, "--push-policy") {
                src.push_policy = PushPolicy::parse(pp)?;
            }
            if let Some(cp) = flag(rest, "--conflict") {
                src.conflict_policy = ConflictPolicy::parse(cp)?;
            }
            if let Some(dp) = flag(rest, "--on-remote-delete") {
                src.remote_delete_policy = RemoteDeletePolicy::parse(dp)?;
            }
            if let Some(n) = flag(rest, "--author-name") {
                src.commit_author_name = Some(n.to_string());
            }
            if let Some(e) = flag(rest, "--author-email") {
                src.commit_author_email = Some(e.to_string());
            }
            if let Some(t) = flag(rest, "--commit-template") {
                src.commit_template = t.to_string();
            }
            // Validate URL/provider up front before inserting.
            transport::resolve_provider(&src.repo_url, src.provider)?;

            let id = db::add_source(&store.conn, &src)?;
            if has_flag(rest, "--token-stdin") {
                let mut token = String::new();
                std::io::stdin().read_to_string(&mut token)?;
                let account = transport::store_token(id, &token)?;
                db::set_source_keyring_ref(&store.conn, id, Some(&account))?;
            }
            let saved = db::get_source(&store.conn, id)?.unwrap();
            let eff = schedule::resolve(&saved, global_default);
            Ok(format!(
                "added git source #{id} “{}” ({} @ {}:{}, schedule {})\n",
                saved.name,
                saved.repo_url,
                saved.branch,
                saved.path_glob,
                eff.format_cli()
            ))
        }
        "list" => {
            let sources = db::list_sources(&store.conn)?;
            if sources.is_empty() {
                return Ok("no git TODO sources configured\n".into());
            }
            let mut out = String::new();
            for s in sources {
                let links = db::links_for_source(&store.conn, s.id)?;
                let linked: Vec<String> = links
                    .iter()
                    .map(|l| {
                        let role = if l.can_push { "pull+push" } else { "pull" };
                        format!("{} [{role}]", project_name(store, l.project_id))
                    })
                    .collect();
                let eff = schedule::resolve(&s, global_default);
                out.push_str(&format!(
                    "#{} {}  {} ({}:{})  schedule={}  push={}{}\n",
                    s.id,
                    s.name,
                    s.repo_url,
                    s.branch,
                    s.path_glob,
                    eff.format_cli(),
                    s.push_policy.as_str(),
                    if linked.is_empty() {
                        String::new()
                    } else {
                        format!("  linked=[{}]", linked.join(", "))
                    }
                ));
            }
            Ok(out)
        }
        "schedule" => {
            let pos = positional(rest, &[]);
            if pos.len() < 2 {
                bail!("usage: metis git source schedule <name> <daily:00:00|every:15m|manual|inherit>");
            }
            let src = db::find_source(&store.conn, pos[0])?;
            let (kind, daily, mins) = apply_schedule_spec(pos[1])?;
            db::update_source_schedule(&store.conn, src.id, kind, &daily, mins)?;
            let updated = db::get_source(&store.conn, src.id)?.unwrap();
            let eff = schedule::resolve(&updated, global_default);
            Ok(format!(
                "updated schedule for “{}” -> {}\n",
                src.name,
                eff.format_cli()
            ))
        }
        "remove" => {
            let pos = positional(rest, &[]);
            let key = pos
                .first()
                .ok_or_else(|| anyhow!("usage: metis git source remove <name|id>"))?;
            let src = db::find_source(&store.conn, key)?;
            if let Some(acc) = src.keyring_ref.as_deref() {
                transport::delete_token(acc);
            }
            db::remove_source(&store.conn, src.id)?;
            Ok(format!("removed git source “{}”\n", src.name))
        }
        other => bail!("unknown `git source` subcommand “{other}”"),
    }
}

fn run_link(store: &mut Store, args: &[String]) -> Result<String> {
    let vflags = ["--pull-mode", "--sections"];
    let pos = positional(args, &vflags);
    if pos.len() < 2 {
        bail!(
            "usage: metis git link <project> <source> [--push] [--replace-push] [--pull-mode mirror|append] [--sections auto|prefix|single|merge]"
        );
    }
    let project_id = find_project(store, pos[0])?;
    let source = db::find_source(&store.conn, pos[1])?;
    let can_push = has_flag(args, "--push");
    let replace_push = has_flag(args, "--replace-push");
    let pull_mode = match flag(args, "--pull-mode") {
        Some(s) => PullMode::parse(s)?,
        None => PullMode::Mirror,
    };
    let section_mode = match flag(args, "--sections") {
        Some(s) => SectionMode::parse(s)?,
        None => SectionMode::Auto,
    };

    db::link_project(
        &mut store.conn,
        project_id,
        source.id,
        can_push,
        replace_push,
        pull_mode,
        section_mode,
    )?;
    let role = if can_push { "pull+push" } else { "pull-only" };
    Ok(format!(
        "linked “{}” -> project “{}” ({role}, sections={})\n",
        source.name,
        project_name(store, project_id),
        section_mode.as_str()
    ))
}

fn run_set_push(store: &mut Store, args: &[String]) -> Result<String> {
    let pos = positional(args, &[]);
    if pos.len() < 2 {
        bail!("usage: metis git set-push <project> <source|none>");
    }
    let project_id = find_project(store, pos[0])?;
    if pos[1].eq_ignore_ascii_case("none") {
        db::set_project_push_target(&mut store.conn, project_id, None)?;
        return Ok(format!(
            "cleared push target on project “{}” (all linked repos are now pull-only)\n",
            project_name(store, project_id)
        ));
    }
    let source = db::find_source(&store.conn, pos[1])?;
    db::set_project_push_target(&mut store.conn, project_id, Some(source.id))?;
    Ok(format!(
        "set push target on project “{}” -> “{}”\n",
        project_name(store, project_id),
        source.name
    ))
}

fn run_unlink(store: &mut Store, args: &[String]) -> Result<String> {
    let pos = positional(args, &[]);
    if pos.len() < 2 {
        bail!("usage: metis git unlink <project> <source>");
    }
    let project_id = find_project(store, pos[0])?;
    let source = db::find_source(&store.conn, pos[1])?;
    if db::unlink_project(&store.conn, project_id, source.id)? {
        Ok(format!(
            "unlinked “{}” from project “{}” (local tasks kept)\n",
            source.name,
            project_name(store, project_id)
        ))
    } else {
        bail!(
            "“{}” was not linked to project “{}”",
            source.name,
            project_name(store, project_id)
        )
    }
}

fn run_pull(store: &mut Store, args: &[String]) -> Result<String> {
    let dry_run = has_flag(args, "--dry-run");
    let pos = positional(args, &[]);
    let links = match pos.first().copied() {
        None => db::all_links(&store.conn)?,
        Some(target) => {
            if let Ok(pid) = find_project(store, target) {
                db::links_for_project(&store.conn, pid)?
            } else {
                let src = db::find_source(&store.conn, target)?;
                db::links_for_source(&store.conn, src.id)?
            }
        }
    };
    if links.is_empty() {
        return Ok("nothing linked to pull\n".into());
    }
    let mut out = String::new();
    for link in links {
        if !link.enabled {
            continue;
        }
        let Some(src) = db::get_source(&store.conn, link.source_id)? else {
            continue;
        };
        let tr = transport_for_source(&src)?;
        let rep = pull_link(store, &src, &link, &tr, dry_run)?;
        out.push_str(&format_pull_report(store, link.project_id, &rep));
    }
    Ok(out)
}

fn run_push(store: &mut Store, args: &[String]) -> Result<String> {
    let dry_run = has_flag(args, "--dry-run");
    let msg = flag(args, "-m").or_else(|| flag(args, "--message"));
    let pos = positional(args, &["-m", "--message"]);
    let proj_key = pos
        .first()
        .ok_or_else(|| anyhow!("usage: metis git push <project> [--dry-run] [-m <msg>]"))?;
    let project_id = find_project(store, proj_key)?;
    let Some(link) = db::push_link_for_project(&store.conn, project_id)? else {
        bail!(
            "project “{}” has no push target configured",
            project_name(store, project_id)
        );
    };
    let src = db::get_source(&store.conn, link.source_id)?
        .ok_or_else(|| anyhow!("git source {} not found", link.source_id))?;
    let tr = transport_for_source(&src)?;
    let rep = push_project(store, project_id, &tr, msg, dry_run)?;
    Ok(format_push_report(store, project_id, &rep))
}

fn run_sync(store: &mut Store, args: &[String], global_default: SyncSchedule) -> Result<String> {
    let dry_run = has_flag(args, "--dry-run");
    let due_only = has_flag(args, "--due-only");
    let pos = positional(args, &[]);

    let project_ids: Vec<Id> = if let Some(key) = pos.first().copied() {
        vec![find_project(store, key)?]
    } else if due_only {
        let due = due_sources(store, global_default, now())?;
        let mut pids: Vec<Id> = Vec::new();
        for src in due {
            for link in db::links_for_source(&store.conn, src.id)? {
                if !pids.contains(&link.project_id) {
                    pids.push(link.project_id);
                }
            }
        }
        pids
    } else {
        let mut pids: Vec<Id> = Vec::new();
        for link in db::all_links(&store.conn)? {
            if !pids.contains(&link.project_id) {
                pids.push(link.project_id);
            }
        }
        pids
    };

    if project_ids.is_empty() {
        return Ok(if due_only {
            "no git sources due for sync\n".into()
        } else {
            "no projects linked to git sources\n".into()
        });
    }

    let mut out = String::new();
    for pid in project_ids {
        let rep = sync_project_with(store, pid, dry_run, |src| {
            Ok(Box::new(transport_for_source(src)?))
        })?;
        for pr in &rep.pulls {
            out.push_str(&format_pull_report(store, pid, pr));
        }
        if let Some(push_r) = &rep.push {
            out.push_str(&format_push_report(store, pid, push_r));
        }
    }
    Ok(out)
}

fn run_status(store: &Store, args: &[String], global_default: SyncSchedule) -> Result<String> {
    let pos = positional(args, &[]);
    let links = match pos.first().copied() {
        Some(key) => db::links_for_project(&store.conn, find_project(store, key)?)?,
        None => db::all_links(&store.conn)?,
    };
    if links.is_empty() {
        return Ok("no git links configured\n".into());
    }
    let current = now();
    let mut out = String::new();
    for link in links {
        let Some(src) = db::get_source(&store.conn, link.source_id)? else {
            continue;
        };
        let eff = schedule::resolve(&src, global_default);
        let last_dt = src
            .last_synced_at
            .as_deref()
            .and_then(schedule::parse_timestamp);
        let next = schedule::next_due_at(eff, last_dt, current)
            .map(|dt| dt.format("%Y-%m-%d %H:%M").to_string())
            .unwrap_or_else(|| "manual".into());
        let role = if link.can_push { "pull+push" } else { "pull" };
        out.push_str(&format!(
            "{}  <-  {} ({})  [{}]  schedule={}  last={}  next={}\n",
            project_name(store, link.project_id),
            src.name,
            src.path_glob,
            role,
            eff.format_cli(),
            src.last_synced_at.as_deref().unwrap_or("never"),
            next
        ));
    }
    Ok(out)
}

fn format_pull_report(store: &Store, project_id: Id, rep: &crate::git_sync::PullReport) -> String {
    let prefix = if rep.dry_run { "[dry-run] " } else { "" };
    if rep.not_modified {
        return format!(
            "{prefix}pull {} -> {}: up to date (304)\n",
            rep.source_name,
            project_name(store, project_id)
        );
    }
    format!(
        "{prefix}pull {} ({}) -> {}: +{} new, ~{} updated, -{} removed upstream\n",
        rep.source_name,
        rep.rel_path,
        project_name(store, project_id),
        rep.added,
        rep.updated,
        rep.removed_upstream
    )
}

fn format_push_report(store: &Store, project_id: Id, rep: &crate::git_sync::PushReport) -> String {
    let prefix = if rep.dry_run { "[dry-run] " } else { "" };
    if rep.conflicts > 0 {
        return format!(
            "{prefix}push {} -> {}: paused ({} conflict(s) flagged for resolution)\n",
            project_name(store, project_id),
            rep.source_name,
            rep.conflicts
        );
    }
    if rep.nothing_to_push {
        return format!(
            "{prefix}push {} -> {}: nothing to push\n",
            project_name(store, project_id),
            rep.source_name
        );
    }
    let sha = rep
        .commit_sha
        .as_deref()
        .map(|s| format!(" ({})", &s[..s.len().min(7)]))
        .unwrap_or_default();
    let mut s = format!(
        "{prefix}push {} -> {} ({}){sha}: ~{} updated, +{} added, -{} removed — {}\n",
        project_name(store, project_id),
        rep.source_name,
        rep.rel_path,
        rep.updated,
        rep.added,
        rep.deleted,
        rep.commit_message
    );
    if rep.dry_run && !rep.diff_preview.is_empty() {
        s.push_str(&rep.diff_preview);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::tests::store;

    fn args(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn cli_source_and_link_enforces_one_push_target_and_default_midnight_schedule() {
        let mut s = store();
        s.add_project("Work", "", "blue").unwrap();

        let out = run_on(
            &mut s,
            &args(&["source", "add", "metis", "https://github.com/honoratkablansi/metis"]),
            SyncSchedule::default(),
        )
        .unwrap();
        assert!(out.contains("schedule daily:00:00"), "{out}");

        run_on(
            &mut s,
            &args(&[
                "source",
                "add",
                "planning",
                "https://github.com/honoratkablansi/planning",
                "--schedule",
                "every:30m",
            ]),
            SyncSchedule::default(),
        )
        .unwrap();

        // Link metis as push, planning as pull-only.
        run_on(&mut s, &args(&["link", "Work", "metis", "--push"]), SyncSchedule::default()).unwrap();
        run_on(&mut s, &args(&["link", "Work", "planning"]), SyncSchedule::default()).unwrap();

        // Second --push fails unless --replace-push or set-push is used.
        assert!(
            run_on(&mut s, &args(&["link", "Work", "planning", "--push"]), SyncSchedule::default())
                .is_err()
        );

        let switch = run_on(
            &mut s,
            &args(&["set-push", "Work", "planning"]),
            SyncSchedule::default(),
        )
        .unwrap();
        assert!(switch.contains("planning"), "{switch}");

        let status = run_on(&mut s, &args(&["status", "Work"]), SyncSchedule::default()).unwrap();
        assert!(status.contains("planning (TODO.md)  [pull+push]  schedule=every:30m"), "{status}");
        assert!(status.contains("metis (TODO.md)  [pull]  schedule=daily:00:00"), "{status}");
    }
}
