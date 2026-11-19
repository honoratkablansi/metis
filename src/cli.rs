//! Command-line entry points, so imports and restores work without the GUI
//! (and without a desktop file-picker portal).
//!
//! ```text
//! metis import-planify [--dry-run] [--replace|--skip-existing] <file>...
//! metis restore [--yes] <file>                 Metis backup (asks; current data backed up first)
//! metis backup                                 write a backup now
//! metis verify-proof <file>                    check a .metis-proof.json file
//! metis notarize --dry-run --task <id>|--project <id>
//! ```

use std::io::{BufRead as _, IsTerminal as _, Write as _};
use std::path::PathBuf;

use anyhow::Context as _;

use crate::import::{FileKind, OnExisting, detect_file, read_planify_file};
use crate::notary::{self, ProofFile, Target};
use crate::settings::Settings;
use crate::store::Store;

const HELP: &str = "\
Metis — your light private project management system

Usage:
  metis                                       start the app
  metis import-planify [options] <file>...    import Planify backup .json or database.db files
        --dry-run         only show what would happen
        --replace         update tasks that already exist to match the backup
        --skip-existing   keep tasks that already exist, import only new ones
        (without --replace/--skip-existing you are asked when tasks already exist)
  metis restore [--yes] <file>                replace all data with a Metis or Planify backup
                                              (asks first; current data is backed up first)
  metis backup                                write a Metis backup now
  metis verify-proof <file>                   check a .metis-proof.json notarization proof
  metis notarize --dry-run --task <id> | --project <id>
                                              show the snapshot and a commitment for it
                                              (nothing is stored or sent)
  metis --help | --version
";

/// Handle CLI arguments. `None` means "no command: start the GUI".
pub fn run(args: &[String]) -> Option<i32> {
    let (cmd, rest) = args.split_first()?;
    let code = match cmd.as_str() {
        "-h" | "--help" | "help" => {
            print!("{HELP}");
            0
        }
        "-V" | "--version" => {
            println!("metis {}", env!("CARGO_PKG_VERSION"));
            0
        }
        "import-planify" => import_planify(rest),
        "restore" => restore(rest),
        "backup" => backup(),
        "verify-proof" => verify_proof(rest),
        "notarize" => notarize(rest),
        // Unknown arguments (e.g. from a desktop launcher) start the app.
        _ => return None,
    };
    Some(code)
}

/// Ask on the terminal; returns the lower-cased first letter of the answer.
/// `None` when there is no terminal to ask on. Release builds on Windows never
/// ask: they are GUI apps, so the shell does not wait for them and would read
/// the answer itself. The caller then asks for `--replace`/`--skip-existing`/`--yes`.
fn ask(question: &str) -> Option<char> {
    if cfg!(all(windows, not(debug_assertions))) || !std::io::stdin().is_terminal() {
        return None;
    }
    print!("{question} ");
    let _ = std::io::stdout().flush();
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line).ok()?;
    Some(
        line.trim()
            .chars()
            .next()
            .unwrap_or('\0')
            .to_ascii_lowercase(),
    )
}

fn backup_dir() -> PathBuf {
    Settings::load()
        .backup_folder
        .map(PathBuf::from)
        .unwrap_or_else(|| Store::data_dir().join("backups"))
}

fn open_store() -> Result<Store, i32> {
    Store::open_default().map_err(|err| {
        eprintln!("metis: cannot open {}: {err:#}", Store::db_path().display());
        1
    })
}

fn import_planify(args: &[String]) -> i32 {
    let dry_run = args.iter().any(|a| a == "--dry-run" || a == "-n");
    let flag_mode = if args.iter().any(|a| a == "--replace") {
        Some(OnExisting::Replace)
    } else if args.iter().any(|a| a == "--skip-existing") {
        Some(OnExisting::Skip)
    } else {
        None
    };
    let files: Vec<PathBuf> = args
        .iter()
        .filter(|a| !a.starts_with('-'))
        .map(PathBuf::from)
        .collect();
    if files.is_empty() {
        eprintln!("usage: metis import-planify [--dry-run] <file>...");
        return 2;
    }
    let mut store = match open_store() {
        Ok(s) => s,
        Err(code) => return code,
    };
    let mut failed = 0;
    let mut backed_up = dry_run;
    for path in &files {
        let name = path.display();
        match detect_file(path) {
            FileKind::Planify => {}
            FileKind::MetisBackup => {
                eprintln!("{name}: this is a Metis backup — use `metis restore` instead");
                failed += 1;
                continue;
            }
            FileKind::Unknown => {
                eprintln!("{name}: not a Planify backup or database");
                failed += 1;
                continue;
            }
        }
        let data = match read_planify_file(path) {
            Ok(d) => d,
            Err(err) => {
                eprintln!("{name}: {err:#}");
                failed += 1;
                continue;
            }
        };
        if data.items.is_empty() && data.projects.iter().all(|p| p.inbox) {
            println!("{name}: empty backup, nothing to import");
            continue;
        }
        let plan = match crate::import::plan(&store, &data) {
            Ok(p) => p,
            Err(err) => {
                eprintln!("{name}: {err:#}");
                failed += 1;
                continue;
            }
        };
        let existing = if plan.needs_choice() {
            format!(
                ", {} already in Metis ({} differ from the backup)",
                plan.existing_tasks, plan.changed_tasks
            )
        } else {
            String::new()
        };
        println!(
            "{name}: {} new tasks, {} new projects, {} new sections{existing}",
            plan.new_tasks, plan.new_projects, plan.new_sections
        );
        if dry_run {
            continue;
        }
        // Existing tasks would be touched: the user decides.
        let on_existing = if !plan.needs_choice() {
            OnExisting::Skip
        } else if let Some(mode) = flag_mode {
            mode
        } else {
            match ask(&format!(
                "{} task(s) already exist. [r]eplace them with the backup, [s]kip them, or [c]ancel?",
                plan.existing_tasks
            )) {
                Some('r') => OnExisting::Replace,
                Some('s') => OnExisting::Skip,
                Some(_) => {
                    println!("{name}: cancelled, nothing was changed");
                    continue;
                }
                None => {
                    eprintln!(
                        "{name}: {} task(s) already exist; re-run with --replace or --skip-existing",
                        plan.existing_tasks
                    );
                    failed += 1;
                    continue;
                }
            }
        };
        if on_existing == OnExisting::Skip
            && plan.new_tasks == 0
            && plan.new_projects == 0
            && plan.new_sections == 0
        {
            println!("{name}: nothing new to import");
            continue;
        }
        // Back up once, before the first real import, so it can be undone.
        if !backed_up {
            match store.backup_to(&backup_dir()) {
                Ok(safety) => println!("current data saved to {}", safety.display()),
                Err(err) => {
                    eprintln!("cannot write a backup, not importing: {err:#}");
                    return 1;
                }
            }
            backed_up = true;
        }
        match crate::import::apply(&mut store, &data, on_existing) {
            Ok(report) => println!("{name}: imported {report}"),
            Err(err) => {
                eprintln!("{name}: import failed, nothing was changed: {err:#}");
                failed += 1;
            }
        }
    }
    if failed > 0 { 1 } else { 0 }
}

fn restore(args: &[String]) -> i32 {
    let yes = args.iter().any(|a| a == "--yes" || a == "-y");
    let files: Vec<&String> = args.iter().filter(|a| !a.starts_with('-')).collect();
    let [file] = files[..] else {
        eprintln!("usage: metis restore [--yes] <file>");
        return 2;
    };
    let path = PathBuf::from(file);
    let kind = detect_file(&path);
    if kind == FileKind::Unknown {
        eprintln!("{file}: neither a Metis nor a Planify backup");
        return 1;
    }
    let mut store = match open_store() {
        Ok(s) => s,
        Err(code) => return code,
    };
    // Restoring replaces every existing task: confirm first.
    let planify = if kind == FileKind::Planify {
        match read_planify_file(&path) {
            Ok(d) => Some(d),
            Err(err) => {
                eprintln!("{file}: {err:#}");
                return 1;
            }
        }
    } else {
        None
    };
    let incoming = match &planify {
        Some(d) => Some(d.items.len()),
        None => std::fs::read_to_string(&path)
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .and_then(|v| v.get("items").and_then(|i| i.as_array()).map(|a| a.len())),
    };
    let Some(incoming) = incoming else {
        eprintln!("{file}: not a Metis backup");
        return 1;
    };
    if !yes && !store.items.is_empty() {
        let question = format!(
            "This replaces all {} existing tasks with the {incoming} tasks in {file}. Continue? [y/N]",
            store.items.len()
        );
        match ask(&question) {
            Some('y') => {}
            Some(_) => {
                println!("cancelled, nothing was changed");
                return 0;
            }
            None => {
                eprintln!(
                    "restore replaces all {} existing tasks; re-run with --yes to confirm",
                    store.items.len()
                );
                return 3;
            }
        }
    }
    match store.backup_to(&backup_dir()) {
        Ok(safety) => println!("current data saved to {}", safety.display()),
        Err(err) => {
            eprintln!("cannot write a safety backup, not restoring: {err:#}");
            return 1;
        }
    }
    let result = match &planify {
        Some(data) => {
            crate::import::restore_from_planify(&mut store, data).map(|r| format!(" ({r})"))
        }
        None => store.restore_from_file(&path).map(|()| String::new()),
    };
    match result {
        Ok(details) => {
            println!("restored {file}{details}");
            0
        }
        Err(err) => {
            eprintln!("restore failed, nothing was changed: {err:#}");
            1
        }
    }
}

fn backup() -> i32 {
    let store = match open_store() {
        Ok(s) => s,
        Err(code) => return code,
    };
    match store.backup_to(&backup_dir()) {
        Ok(path) => {
            println!("{}", path.display());
            0
        }
        Err(err) => {
            eprintln!("backup failed: {err:#}");
            1
        }
    }
}

fn verify_proof(args: &[String]) -> i32 {
    let [file] = args else {
        eprintln!("usage: metis verify-proof <file>");
        return 2;
    };
    let checked = std::fs::read(file)
        .with_context(|| format!("reading {file}"))
        .and_then(|bytes| ProofFile::parse(&bytes))
        .and_then(|proof| Ok((notary::verify_offline(&proof)?, proof)));
    match checked {
        Ok((ok, proof)) => {
            println!(
                "\u{2714} Snapshot matches commitment {}. {:?} ({})",
                notary::to_hex(&ok.commitment),
                ok.title,
                ok.kind.as_str()
            );
            if proof.tx_hash.is_some() {
                println!("On-chain check: not available yet (phase N1)");
            } else {
                println!("On-chain check: not yet submitted");
            }
            0
        }
        Err(err) => {
            eprintln!("\u{2718} {file}: {err:#}");
            1
        }
    }
}

fn notarize(args: &[String]) -> i32 {
    const USAGE: &str = "usage: metis notarize --dry-run --task <id> | --project <id>";
    let target = match args
        .iter()
        .position(|a| a == "--task" || a == "--project")
        .and_then(|at| Some((args[at].as_str(), args.get(at + 1)?.parse().ok()?)))
    {
        Some(("--task", id)) => Target::Task(id),
        Some((_, id)) => Target::Project(id),
        None => {
            eprintln!("{USAGE}");
            return 2;
        }
    };
    if !args.iter().any(|a| a == "--dry-run" || a == "-n") {
        eprintln!("notarizing needs Midnight, which isn't available yet; only --dry-run works");
        eprintln!("{USAGE}");
        return 2;
    }
    let store = match open_store() {
        Ok(s) => s,
        Err(code) => return code,
    };
    let result = notary::snapshot(&store, target).and_then(|snapshot| {
        let salt = notary::new_salt()?;
        Ok((
            notary::commitment(&salt, &notary::digest(&snapshot)),
            snapshot,
        ))
    });
    match result {
        Ok((commitment, snapshot)) => {
            println!("{}", String::from_utf8_lossy(&snapshot));
            println!(
                "commitment {} (with a fresh random salt; nothing was stored or sent)",
                notary::to_hex(&commitment)
            );
            0
        }
        Err(err) => {
            eprintln!("metis: {err:#}");
            1
        }
    }
}
