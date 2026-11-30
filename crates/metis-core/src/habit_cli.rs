//! `metis habit …` (`docs/HABITS.md` §6).

use anyhow::{Result, anyhow, bail};
use chrono::NaiveDate;

use crate::habit::{Habit, HabitDraft, week_days, week_start};
use crate::settings::{Settings, StartOfWeek};
use crate::store::{Id, Store, today};

pub const HELP: &str = "  metis habit list [--week YYYY-MM-DD]        habits with the week's ticks, progress and streak
  metis habit add <name> [--days N] [--project <name>]
                                              add a habit (N days per week, default 3)
  metis habit check <name|id> [--day YYYY-MM-DD]
                                              tick a day (default today; not in the future)
  metis habit uncheck <name|id> [--day YYYY-MM-DD]
                                              untick a day
";

pub fn run(args: &[String]) -> i32 {
    let mut store = match Store::open_default() {
        Ok(s) => s,
        Err(err) => {
            eprintln!("metis: cannot open {}: {err:#}", Store::db_path().display());
            return 1;
        }
    };
    let sow = Settings::load().start_week;
    match run_on(&mut store, args, today(), sow) {
        Ok(out) => {
            print!("{out}");
            0
        }
        Err(err) => {
            eprintln!("metis habit: {err:#}");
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

fn parse_day(s: &str) -> Result<NaiveDate> {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").map_err(|_| anyhow!("not a date (YYYY-MM-DD): {s}"))
}

/// Positional arguments: everything that isn't a flag or a flag's value.
fn positional(args: &[String]) -> Vec<&str> {
    let mut out = Vec::new();
    let mut skip = false;
    for a in args {
        if skip {
            skip = false;
        } else if a.starts_with("--") {
            skip = true;
        } else {
            out.push(a.as_str());
        }
    }
    out
}

/// A habit by id or by name (case-insensitive). Ambiguous names fail and
/// list the matches.
pub fn find<'a>(store: &'a Store, key: &str) -> Result<&'a Habit> {
    if let Ok(id) = key.parse::<Id>()
        && let Some(h) = store.habit(id)
    {
        return Ok(h);
    }
    let matches: Vec<&Habit> = store
        .habits
        .iter()
        .filter(|h| h.name.eq_ignore_ascii_case(key.trim()))
        .collect();
    match matches.as_slice() {
        [h] => Ok(h),
        [] => bail!("no habit named “{key}” (see `metis habit list`)"),
        many => bail!(
            "“{key}” matches several habits, use an id: {}",
            many.iter()
                .map(|h| format!("{} ({})", h.id, project_name(store, h)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

fn project_name(store: &Store, h: &Habit) -> String {
    match h.project_id.and_then(|p| store.project(p)) {
        Some(p) if p.is_inbox => "Inbox".into(),
        Some(p) => p.name.clone(),
        None => "no project".into(),
    }
}

pub fn run_on(
    store: &mut Store,
    args: &[String],
    today: NaiveDate,
    sow: StartOfWeek,
) -> Result<String> {
    let (cmd, rest) = args
        .split_first()
        .ok_or_else(|| anyhow!("missing command\n\n{HELP}"))?;
    match cmd.as_str() {
        "list" => {
            let day = flag(rest, "--week")
                .map(parse_day)
                .transpose()?
                .unwrap_or(today);
            Ok(list(store, week_start(day, sow), today, sow))
        }
        "add" => {
            let name = positional(rest).join(" ");
            let days: u8 = match flag(rest, "--days") {
                Some(d) => d
                    .parse()
                    .ok()
                    .filter(|n| (1..=7).contains(n))
                    .ok_or_else(|| anyhow!("--days takes 1 to 7"))?,
                None => 3,
            };
            let project_id = match flag(rest, "--project") {
                Some(p) => Some(
                    store
                        .projects
                        .iter()
                        .find(|x| {
                            x.name.eq_ignore_ascii_case(p)
                                || (x.is_inbox && p.eq_ignore_ascii_case("inbox"))
                        })
                        .ok_or_else(|| anyhow!("no project named “{p}”"))?
                        .id,
                ),
                None => None,
            };
            let id = store.add_habit(&HabitDraft {
                name,
                weekly_target: days,
                project_id,
                ..Default::default()
            })?;
            Ok(format!("added habit {id}\n"))
        }
        "check" | "uncheck" => {
            let key = positional(rest).join(" ");
            if key.is_empty() {
                bail!("which habit? (name or id)");
            }
            let day = flag(rest, "--day")
                .map(parse_day)
                .transpose()?
                .unwrap_or(today);
            let (id, name) = {
                let h = find(store, &key)?;
                (h.id, h.name.clone())
            };
            let on = cmd == "check";
            store.set_habit_day(id, day, on, today)?;
            let start = week_start(day, sow);
            let target = store.habit(id).map_or(7, |h| h.weekly_target);
            Ok(format!(
                "{} {name} on {}: {}/{target} that week\n",
                if on { "ticked" } else { "unticked" },
                day.format("%a %b %-d"),
                store.habit_week_count(id, start)
            ))
        }
        other => bail!("unknown command “{other}”\n\n{HELP}"),
    }
}

fn list(store: &Store, start: NaiveDate, today: NaiveDate, sow: StartOfWeek) -> String {
    let days = week_days(start);
    let mut out = format!(
        "Week of {}\n{:<4} {:<24} {:<14} {}\n",
        start.format("%a %b %-d, %Y"),
        "id",
        "habit",
        days.iter()
            .map(|d| d
                .format("%a")
                .to_string()
                .chars()
                .next()
                .unwrap_or(' ')
                .to_string())
            .collect::<Vec<_>>()
            .join(" "),
        "week   streak  project"
    );
    for h in store.active_habits() {
        let cells = days
            .iter()
            .map(|d| {
                if store.habit_checked(h.id, *d) {
                    "x"
                } else if *d > today {
                    " "
                } else {
                    "."
                }
            })
            .collect::<Vec<_>>()
            .join(" ");
        let count = store.habit_week_count(h.id, start);
        let streak = store.habit_streak(h.id, today, sow);
        let name: String = h.name.chars().take(24).collect();
        let project = if h.project_id.is_some() {
            project_name(store, h)
        } else {
            String::new()
        };
        let line = format!(
            "{:<4} {:<24} {:<14} {:<6} {:<7}{}",
            h.id,
            name,
            cells,
            format!("{count}/{}", h.weekly_target),
            if streak == 0 {
                "-".into()
            } else {
                format!("{streak} wk")
            },
            project
        );
        out.push_str(line.trim_end());
        out.push('\n');
    }
    if store.active_habits().next().is_none() {
        out.push_str("no habits yet (metis habit add <name> --days N)\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;

    fn args(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    fn d(s: &str) -> NaiveDate {
        parse_day(s).unwrap()
    }

    #[test]
    fn add_check_list_and_errors() {
        let mut s = Store::open(Connection::open_in_memory().unwrap()).unwrap();
        let today = d("2026-11-20");
        let mon = StartOfWeek::Monday;
        assert_eq!(
            run_on(&mut s, &args("add Read 20 minutes --days 5"), today, mon).unwrap(),
            "added habit 1\n"
        );
        assert!(run_on(&mut s, &args("add Run --days 9"), today, mon).is_err());
        assert!(run_on(&mut s, &args("add Run --project Nowhere"), today, mon).is_err());
        run_on(&mut s, &args("add Run --project inbox"), today, mon).unwrap();

        let out = run_on(&mut s, &args("check read 20 MINUTES"), today, mon).unwrap();
        assert_eq!(out, "ticked Read 20 minutes on Fri Nov 20: 1/5 that week\n");
        run_on(&mut s, &args("check 1 --day 2026-11-17"), today, mon).unwrap();
        // The future is refused, and so are bad dates.
        assert!(run_on(&mut s, &args("check 1 --day 2026-11-21"), today, mon).is_err());
        assert!(run_on(&mut s, &args("check 1 --day 21/11"), today, mon).is_err());
        let list = run_on(&mut s, &args("list"), today, mon).unwrap();
        assert!(list.contains("Read 20 minutes"), "{list}");
        assert!(list.contains(". x . . x"), "{list}");
        assert!(list.contains("2/5"), "{list}");
        assert!(
            list.lines()
                .any(|l| l.contains("Run") && l.ends_with("Inbox")),
            "{list}"
        );
        run_on(&mut s, &args("uncheck 1"), today, mon).unwrap();
        assert!(!s.habit_checked(1, today));
        assert!(run_on(&mut s, &args("check Nothing"), today, mon).is_err());
    }

    #[test]
    fn ambiguous_names_list_the_matches() {
        let mut s = Store::open(Connection::open_in_memory().unwrap()).unwrap();
        let today = d("2026-11-20");
        let mon = StartOfWeek::Monday;
        run_on(&mut s, &args("add Run"), today, mon).unwrap();
        run_on(&mut s, &args("add Run --project Inbox"), today, mon).unwrap();
        let err = run_on(&mut s, &args("check run"), today, mon)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("several") && err.contains("1 (no project)") && err.contains("2 (Inbox)"),
            "{err}"
        );
        run_on(&mut s, &args("check 2"), today, mon).unwrap();
        assert!(s.habit_checked(2, today));
    }
}
