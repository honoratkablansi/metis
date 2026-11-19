//! Command-line entry points, so imports and restores work without the GUI
//! (and without a desktop file-picker portal).
//!
//! ```text
//! metis import-planify [--dry-run] <file>...   Planify backup .json or database.db
//! metis restore <file>                         Metis backup (current data is backed up first)
//! metis backup                                 write a backup now
//! ```

use std::path::PathBuf;

use crate::import::{FileKind, detect_file, read_planify_file};
use crate::settings::Settings;
use crate::store::Store;

const HELP: &str = "\
Metis — your light private project management system

Usage:
  metis                                       start the app
  metis import-planify [--dry-run] <file>...  import Planify backup .json or database.db files
  metis restore <file>                        replace all data with a Metis backup
                                              (a backup of the current data is written first)
  metis backup                                write a Metis backup now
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
        // Unknown arguments (e.g. from a desktop launcher) start the app.
        _ => return None,
    };
    Some(code)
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
        if dry_run {
            println!(
                "{name}: would import {} projects, {} sections, {} tasks, {} labels, {} reminders",
                data.projects.iter().filter(|p| !p.inbox).count(),
                data.sections.len(),
                data.items.len(),
                data.labels.len(),
                data.reminders.len()
            );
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
        match crate::import::apply(&mut store, &data) {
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
    let [file] = args else {
        eprintln!("usage: metis restore <file>");
        return 2;
    };
    let path = PathBuf::from(file);
    if detect_file(&path) == FileKind::Planify {
        eprintln!("{file}: this is a Planify file — use `metis import-planify` instead");
        return 1;
    }
    let mut store = match open_store() {
        Ok(s) => s,
        Err(code) => return code,
    };
    match store.backup_to(&backup_dir()) {
        Ok(safety) => println!("current data saved to {}", safety.display()),
        Err(err) => {
            eprintln!("cannot write a safety backup, not restoring: {err:#}");
            return 1;
        }
    }
    match store.restore_from_file(&path) {
        Ok(()) => {
            println!("restored {file}");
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
