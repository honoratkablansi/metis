//! `metis team …`: the team features without the GUI, for scripts, tests
//! and headless use (`docs/TEAMS.md`). The same code paths as the app.

use std::path::Path;

use anyhow::{Context as _, Result, anyhow, bail};
use serde_json::json;

use super::Identity;
use super::crypto::to_hex;
use super::event::TaskStatus;
use super::keystore;
use super::session::{self, Invite, Session};
use super::verify::Role;
use crate::store::Store;

pub const HELP: &str = "  metis team identity --name <name>           make this device's team identity (prints the recovery
                                              phrase once: write it down)
  metis team rotate                           replace the key (reads the recovery phrase from stdin)
  metis team list                             teams, people and tasks
  metis team create --project <name> --folder <dir> | --relay <https://…>
                                              share a project with a team through a shared folder
                                              or a relay
  metis team invite --team <name> --out <file>   write an invite (a secret until used)
  metis team join <invite file>               ask to join a team
  metis team sync [--team <name>]             publish and fetch updates
  metis team accept --team <name> --member <id prefix>
  metis team remove --team <name> --member <id prefix>
  metis team commit|release --team <name> --task <title>
  metis team status --team <name> --task <title> --set in_progress|blocked|done|reopened [--reason <text>]
  metis team comment --team <name> --task <title> --text <text>
";

pub fn run(args: &[String]) -> i32 {
    match dispatch(args) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("metis team: {e:#}");
            1
        }
    }
}

fn flag<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
}

fn need<'a>(args: &'a [String], name: &str) -> Result<&'a str> {
    flag(args, name).ok_or_else(|| anyhow!("{name} is required"))
}

fn identity(store: &Store) -> Result<Identity> {
    let (id, key_log, _) = store
        .team_identity()?
        .context("no team identity yet: run `metis team identity --name …`")?;
    let keys = keystore::default_store()
        .load()?
        .context("this device's team keys are missing from the keyring")?;
    Ok(Identity { id, key_log, keys })
}

fn team_named(store: &Store, name: &str) -> Result<super::db::TeamRow> {
    store
        .teams()?
        .into_iter()
        .find(|t| t.name.eq_ignore_ascii_case(name))
        .with_context(|| format!("no team named {name:?}"))
}

fn task_uuid(store: &Store, team: &super::db::TeamRow, title: &str) -> Result<String> {
    let project = team.project_id.context("the team has no project")?;
    let item = store
        .items
        .iter()
        .find(|i| i.project_id == project && i.content.eq_ignore_ascii_case(title))
        .with_context(|| format!("no task {title:?} in the team project"))?;
    store
        .item_team_uuid(item.id)?
        .with_context(|| format!("{title:?} isn't shared with the team yet (sync first)"))
}

fn sync_one(
    store: &mut Store,
    me: &Identity,
    team: &super::db::TeamRow,
) -> Result<session::Synced> {
    let facts = session::local_facts(store, team)?;
    let mut carrier = session::carrier_for(store, team, me)?;
    Session::open(store, team.id, me)?.sync(carrier.as_mut(), &facts)
}

fn member_prefix(
    store: &mut Store,
    me: &Identity,
    team: &super::db::TeamRow,
    prefix: &str,
) -> Result<([u8; 32], String)> {
    let facts = session::local_facts(store, team)?;
    let (eval, _) = Session::open(store, team.id, me)?.evaluate(&facts)?;
    let hits: Vec<_> = eval
        .people
        .values()
        .filter(|p| to_hex(&p.id).starts_with(&prefix.to_lowercase()))
        .collect();
    match hits.as_slice() {
        [p] => Ok((p.id, p.name.clone().unwrap_or_default())),
        [] => bail!("nobody in the team has an id starting with {prefix}"),
        _ => bail!("{prefix} matches more than one person; give more digits"),
    }
}

fn dispatch(args: &[String]) -> Result<()> {
    let (cmd, rest) = args
        .split_first()
        .ok_or_else(|| anyhow!("which command? see `metis --help`"))?;
    let mut store = Store::open_default()?;
    match cmd.as_str() {
        "identity" => {
            let name = need(rest, "--name")?;
            let (me, root) = Identity::create(&*keystore::default_store())?;
            store.set_team_identity(&me.id, &me.key_log, name)?;
            println!("Team identity {} made for {name}.", &to_hex(&me.id)[..16]);
            println!(
                "Recovery phrase (write it down; it isn't shown again):\n{}",
                root.phrase()
            );
        }
        "rotate" => {
            let mut me = identity(&store)?;
            let mut phrase = String::new();
            std::io::stdin().read_line(&mut phrase)?;
            me.rotate(phrase.trim(), &*keystore::default_store())?;
            let name = store
                .team_identity()?
                .map(|(_, _, n)| n)
                .unwrap_or_default();
            store.set_team_identity(&me.id, &me.key_log, &name)?;
            for t in store.teams()? {
                Session::open(&mut store, t.id, &me)?.announce_rotation()?;
            }
            println!(
                "Key replaced (generation {}). Sync your teams to tell them.",
                me.key_log.current_generation()
            );
        }
        "list" => {
            let me = identity(&store)?;
            println!(
                "You: {} ({})",
                store
                    .team_identity()?
                    .map(|(_, _, n)| n)
                    .unwrap_or_default(),
                &to_hex(&me.id)[..16]
            );
            for t in store.teams()? {
                let facts = session::local_facts(&store, &t)?;
                let (eval, events) = Session::open(&mut store, t.id, &me)?.evaluate(&facts)?;
                let view = super::view::build(&eval, &events);
                println!(
                    "\n{} ({}, {} events, {} unverified)",
                    t.name,
                    t.role,
                    events.len(),
                    view.rejected
                );
                for p in view.people.values() {
                    let role = match p.role {
                        Role::Lead => "lead",
                        Role::Member => "member",
                        Role::Requested => "asking to join",
                        Role::Removed => "removed",
                    };
                    println!(
                        "  {} {:<20} {role}",
                        &to_hex(&p.id)[..16],
                        view.name_of(&p.id)
                    );
                }
                for task in view.tasks.values().filter(|t| !t.removed) {
                    let who = task
                        .committed
                        .map(|c| view.name_of(&c))
                        .unwrap_or_else(|| "-".into());
                    println!("  · {:<30} {:<12} {:?}", task.def.title, who, task.status);
                }
            }
        }
        "create" => {
            let me = identity(&store)?;
            let project_name = need(rest, "--project")?;
            let carrier = match (flag(rest, "--folder"), flag(rest, "--relay")) {
                (Some(folder), None) => {
                    if !Path::new(folder).is_dir() {
                        bail!("{folder} isn't a folder");
                    }
                    json!({"folder": folder})
                }
                (None, Some(url)) => json!({"relay": url}),
                _ => bail!("give --folder <dir> or --relay <url>"),
            };
            let project = store
                .projects
                .iter()
                .find(|p| p.name.eq_ignore_ascii_case(project_name))
                .map(|p| p.id)
                .with_context(|| format!("no project named {project_name:?}"))?;
            let my_name = store
                .team_identity()?
                .map(|(_, _, n)| n)
                .unwrap_or_default();
            let team =
                session::create_team(&mut store, &me, &my_name, project, project_name, carrier)?;
            let row = store.team(team)?.context("team vanished")?;
            sync_one(&mut store, &me, &row)?;
            println!("{project_name} is now a team project ({}).", row.uuid);
        }
        "invite" => {
            let team = team_named(&store, need(rest, "--team")?)?;
            let out = need(rest, "--out")?;
            let carrier = store
                .team_config(team.id)?
                .get("carrier")
                .cloned()
                .unwrap_or_default();
            let invite = session::invite(&mut store, team.id, carrier)?;
            std::fs::write(out, serde_json::to_vec_pretty(&invite.to_json())?)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                std::fs::set_permissions(out, std::fs::Permissions::from_mode(0o600))?;
            }
            println!("Invite written to {out}. Send it privately.");
        }
        "join" => {
            let me = identity(&store)?;
            let file = rest.first().context("which invite file?")?;
            let invite = Invite::from_json(&serde_json::from_slice(&std::fs::read(file)?)?)?;
            let my_name = store
                .team_identity()?
                .map(|(_, _, n)| n)
                .unwrap_or_default();
            let team = session::join(&mut store, &me, &my_name, &invite)?;
            let row = store.team(team)?.context("team vanished")?;
            sync_one(&mut store, &me, &row)?;
            println!(
                "Asked to join {}. Sync again once a lead accepts you.",
                invite.name
            );
        }
        "sync" => {
            let me = identity(&store)?;
            let teams = match flag(rest, "--team") {
                Some(name) => vec![team_named(&store, name)?],
                None => store.teams()?,
            };
            for t in teams {
                let out = sync_one(&mut store, &me, &t)?;
                println!(
                    "{}: {} new, {} tasks, {} feed entries, {} unverified",
                    t.name,
                    out.received,
                    out.view.tasks.values().filter(|t| !t.removed).count(),
                    out.view.feed.len(),
                    out.view.rejected
                );
                for (id, name) in out.join_requests {
                    println!("  asking to join: {} {name}", &to_hex(&id)[..16]);
                }
            }
        }
        "accept" | "remove" => {
            let me = identity(&store)?;
            let team = team_named(&store, need(rest, "--team")?)?;
            let (member, name) = member_prefix(&mut store, &me, &team, need(rest, "--member")?)?;
            let facts = session::local_facts(&store, &team)?;
            {
                let mut s = Session::open(&mut store, team.id, &me)?;
                if cmd == "accept" {
                    s.accept(&facts, &member, &name)?;
                } else {
                    s.remove(&facts, &member, None)?;
                }
            }
            session::carrier_for(&store, &team, &me)?
                .set_access(&member, if cmd == "accept" { "member" } else { "removed" })?;
            sync_one(&mut store, &me, &team)?;
            println!(
                "{} {name}.",
                if cmd == "accept" {
                    "Accepted"
                } else {
                    "Removed"
                }
            );
        }
        "commit" | "release" | "status" | "comment" => {
            let me = identity(&store)?;
            let team = team_named(&store, need(rest, "--team")?)?;
            let task = task_uuid(&store, &team, need(rest, "--task")?)?;
            {
                let mut s = Session::open(&mut store, team.id, &me)?;
                match cmd.as_str() {
                    "commit" => s.commit(&task)?,
                    "release" => s.release(&task)?,
                    "status" => {
                        let status = match need(rest, "--set")? {
                            "in_progress" => TaskStatus::InProgress,
                            "blocked" => TaskStatus::Blocked,
                            "done" => TaskStatus::Done,
                            "reopened" => TaskStatus::Reopened,
                            other => bail!("unknown status {other:?}"),
                        };
                        s.set_status(&task, status, flag(rest, "--reason").map(String::from))?;
                    }
                    _ => {
                        s.comment(&task, need(rest, "--text")?, None)?;
                    }
                }
            }
            sync_one(&mut store, &me, &team)?;
            println!("Done.");
        }
        other => bail!("unknown team command {other:?}; see `metis --help`"),
    }
    Ok(())
}
