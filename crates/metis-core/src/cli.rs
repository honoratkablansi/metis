//! Command-line entry points, so imports and restores work without the GUI
//! (and without a desktop file-picker portal).
//!
//! ```text
//! metis import [--dry-run] [--replace|--skip-existing] <file>...
//! metis restore [--yes] <file>                 Metis backup (asks; current data backed up first)
//! metis backup                                 write a backup now
//! metis verify-proof [--offline] [--indexer <url>] <file>   check a .metis-proof.json file
//! metis notarize --dry-run --task <id>|--project <id>
//! metis notarize --task <id>|--project <id> [--out <file>]   with the app's Notarize settings
//! metis notarize --resume                      finish unfinished notarizations
//! metis notarize --task <id>|--project <id> --dev-sidecar <main.js> --dev-config <file> [--out <file>]
//! metis notarize --task <id>|--project <id> --native --dev-config <file> [--out <file>]
//! metis notarize --native --dev-config <file> --wallet
//! metis notarize --native --dev-config <file> --register-dust
//! metis notarize --native --dev-config <file> --transfer <tNIGHT> --to <address>
//! metis notarize --native --dev-config <file> --deploy
//! metis notarize --register-dust
//! metis notarize --deploy [--on-public-network]
//! metis stake --new-referee | --native --dev-config <file> --deploy|--create|--settle|--expire|--show …
//! ```

use std::io::{BufRead as _, IsTerminal as _, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context as _, anyhow, bail};
use serde_json::{Value, json};

use crate::import::{FileKind, OnExisting, detect_file, read_external_file};
use crate::indexer;
use crate::notarize::{self, Event, Notary, NotaryConfig, Recorded, ResumeStep};
use crate::notary::{self, ProofFile, Target};
use crate::settings::Settings;
use crate::sidecar::Sidecar;
use crate::store::{NotarizationStatus, NotarizationTx, Store};

const HELP: &str = "\
Metis — your light private project management system

Usage:
  metis                                       start the app
  metis import [options] <file>...            import another app's backup .json or database.db files
        --dry-run         only show what would happen
        --replace         update tasks that already exist to match the backup
        --skip-existing   keep tasks that already exist, import only new ones
        (without --replace/--skip-existing you are asked when tasks already exist)
  metis restore [--yes] <file>                replace all data with a backup (Metis or another app)
                                              (asks first; current data is backed up first)
  metis backup                                write a Metis backup now
  metis verify-proof [options] <file>         check a .metis-proof.json notarization proof: the file,
                                              then on-chain through the network's public indexer
        --offline         check the file only; don't contact the indexer
        --indexer <url>   use this indexer GraphQL URL instead of the network's default
                          (preprod needs METIS_BLOCKFROST_TOKEN unless --indexer is given)
        exit status: 0 valid, 1 not valid or not found, 3 couldn't check (network or indexer trouble)
  metis notarize --dry-run --task <id> | --project <id>
                                              show the snapshot and a commitment for it
                                              (nothing is stored or sent)
  metis notarize --task <id> | --project <id> [--out <file>]
                                              notarize on Midnight with the app's Notarize settings
                                              (Preferences → Accounts → Midnight; must be turned on)
                                              and write the proof (default <title>.metis-proof.json).
                                              Runs in-process; METIS_NOTARIZE_BACKEND=sidecar (or
                                              notarize.backend in settings.json) uses the sidecar
  metis notarize --resume                     look up or resend unfinished notarizations
  metis notarize --register-dust              register the Notarize wallet's NIGHT for DUST
                                              (with the app's Notarize settings, like the button)
  metis notarize --deploy [--on-public-network]
                                              deploy a new notary contract from the Notarize wallet
                                              and set it for the current network (local devnet only
                                              unless --on-public-network)
  metis --help | --version

Habits (docs/HABITS.md):
{HABIT_HELP}
Habit stakes (docs/HABITS.md §9.4; local Midnight devnet for now):
{STAKE_HELP}
Teams (docs/TEAMS.md):
{TEAM_HELP}  metis relay --data <dir> [--listen 127.0.0.1:8787]
                                              run a team relay (put HTTPS in front of it)
Remote Git TODO sync (doc/GIT-SYNC.md):
{GIT_HELP}

Development (local Midnight devnet only, see docs/NOTARIZE.md):
  metis notarize --task <id> | --project <id> --dev-sidecar <main.js> --dev-config <file> [--out <file>]
                                              notarize through the sidecar and export the proof
        --dev-sidecar     the built sidecar (midnight/sidecar/dist/main.js), run with `node`
        --dev-config      JSON file with the sidecar's init parameters, seed included;
                          networkId must be \"undeployed\"
        --out <file>      where to write the proof (default notarization-<id>.metis-proof.json)
  metis notarize --task <id> | --project <id> --native --dev-config <file> [--out <file>]
                                              the same, in-process in Rust: no Node, no proof server
  metis notarize --native --dev-config <file> --wallet
                                              show the wallet's address, NIGHT and DUST from the chain
  metis notarize --native --dev-config <file> --register-dust
                                              register the wallet's NIGHT for DUST
  metis notarize --native --dev-config <file> --transfer <tNIGHT> --to <address>
                                              send tNIGHT to another address (fee paid with DUST)
  metis notarize --native --dev-config <file> --deploy
                                              deploy a new notary contract (contractAddress not needed)
        --on-public-network  allow a dev config for preview or preprod (it holds a seed: test
                             wallets only)
";

#[cfg(feature = "native")]
const STAKE_HELP: &str = crate::stake::cli::HELP;
#[cfg(not(feature = "native"))]
const STAKE_HELP: &str = "  (needs a build with the `native` feature)\n";

/// Handle CLI arguments. `None` means "no command: start the GUI".
pub fn run(args: &[String]) -> Option<i32> {
    let (cmd, rest) = args.split_first()?;
    let code = match cmd.as_str() {
        "-h" | "--help" | "help" => {
            print!(
                "{}",
                HELP.replace("{TEAM_HELP}", crate::team::cli::HELP)
                    .replace("{HABIT_HELP}", crate::habit_cli::HELP)
                    .replace("{STAKE_HELP}", STAKE_HELP)
                    .replace("{GIT_HELP}", crate::git_sync::cli::HELP)
            );
            0
        }
        "-V" | "--version" => {
            println!("metis {}", crate::VERSION);
            0
        }
        "import" => import_external(rest),
        "restore" => restore(rest),
        "backup" => backup(),
        "verify-proof" => verify_proof(rest),
        "notarize" => notarize(rest),
        "team" => crate::team::cli::run(rest),
        "habit" => crate::habit_cli::run(rest),
        "git" => crate::git_sync::cli::run(rest),
        #[cfg(feature = "native")]
        "stake" => crate::stake::cli::run(rest),
        #[cfg(not(feature = "native"))]
        "stake" => {
            eprintln!("metis: stakes need a build with the `native` feature (the default)");
            2
        }
        "relay" => crate::team::relay::run(rest),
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

fn import_external(args: &[String]) -> i32 {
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
        eprintln!("usage: metis import [--dry-run] <file>...");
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
            FileKind::External => {}
            FileKind::MetisBackup => {
                eprintln!("{name}: this is a Metis backup — use `metis restore` instead");
                failed += 1;
                continue;
            }
            FileKind::Unknown => {
                eprintln!("{name}: not a supported backup or database");
                failed += 1;
                continue;
            }
        }
        let data = match read_external_file(path) {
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
        eprintln!("{file}: not a supported backup");
        return 1;
    }
    let mut store = match open_store() {
        Ok(s) => s,
        Err(code) => return code,
    };
    // Restoring replaces every existing task: confirm first.
    let external = if kind == FileKind::External {
        match read_external_file(&path) {
            Ok(d) => Some(d),
            Err(err) => {
                eprintln!("{file}: {err:#}");
                return 1;
            }
        }
    } else {
        None
    };
    let incoming = match &external {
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
    let result = match &external {
        Some(data) => {
            crate::import::restore_from_external(&mut store, data).map(|r| format!(" ({r})"))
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

/// `verify-proof` exit codes (also in `HELP`).
const PROOF_VALID: i32 = 0;
const PROOF_INVALID: i32 = 1;
const USAGE_ERROR: i32 = 2;
const PROOF_UNCHECKED: i32 = 3;

fn verify_proof(args: &[String]) -> i32 {
    verify_proof_to(
        args,
        &mut std::io::stdout().lock(),
        &mut std::io::stderr().lock(),
    )
}

/// `metis verify-proof`: the offline check (N0), then the on-chain check
/// (N1) unless `--offline`. Writes to `out`/`err` so tests can read them.
pub fn verify_proof_to(
    args: &[String],
    out: &mut dyn std::io::Write,
    err: &mut dyn std::io::Write,
) -> i32 {
    const USAGE: &str = "usage: metis verify-proof [--offline] [--indexer <url>] <file>";
    let mut offline = false;
    let mut indexer_url = None;
    let mut files = Vec::new();
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--offline" => offline = true,
            "--indexer" => {
                let Some(url) = rest.next() else {
                    let _ = writeln!(err, "{USAGE}");
                    return USAGE_ERROR;
                };
                indexer_url = Some(url.as_str());
            }
            a if a.starts_with('-') => {
                let _ = writeln!(err, "unknown option {a}\n{USAGE}");
                return USAGE_ERROR;
            }
            _ => files.push(arg),
        }
    }
    let [file] = files[..] else {
        let _ = writeln!(err, "{USAGE}");
        return USAGE_ERROR;
    };
    let checked = std::fs::read(file)
        .with_context(|| format!("reading {file}"))
        .and_then(|bytes| ProofFile::parse(&bytes))
        .and_then(|proof| Ok((notary::verify_offline(&proof)?, proof)));
    let (ok, proof) = match checked {
        Ok(checked) => checked,
        Err(e) => {
            let _ = writeln!(err, "\u{2718} {file}: {e:#}");
            return PROOF_INVALID;
        }
    };
    let what = format!("{:?} ({})", ok.title, ok.kind.as_str());
    let snapshot_ok = format!(
        "\u{2714} Snapshot matches commitment {}. {what}",
        notary::to_hex(&ok.commitment)
    );
    if offline {
        let _ = writeln!(out, "{snapshot_ok}\nOn-chain check: skipped (--offline)");
        return PROOF_VALID;
    }
    let (Some(tx_hash), Some(contract), Some(network)) =
        (&proof.tx_hash, &proof.contract, &proof.network)
    else {
        let _ = writeln!(out, "{snapshot_ok}");
        let missing = if proof.tx_hash.is_none() {
            "the proof has no transaction: it was not submitted, so it proves nothing about time"
        } else if proof.contract.is_none() {
            "the proof has a transaction but no contract address"
        } else {
            "the proof has a transaction but no network"
        };
        let _ = writeln!(err, "\u{2718} Not verifiable on-chain: {missing}");
        return PROOF_INVALID;
    };
    let endpoint = match indexer_url.map_or_else(
        || indexer::Endpoint::for_network(network),
        indexer::Endpoint::custom,
    ) {
        Ok(endpoint) => endpoint,
        Err(e) => {
            let _ = writeln!(out, "{snapshot_ok}");
            let _ = writeln!(err, "? Couldn't check on-chain: {e:#}");
            return PROOF_UNCHECKED;
        }
    };
    let claim = indexer::Claim {
        contract,
        tx_hash,
        commitment: &ok.commitment,
        block_height: proof.block_height,
        block_time_ms: proof.block_time_ms,
    };
    match indexer::verify(&endpoint, &claim) {
        Ok(indexer::Verdict::Valid(chain)) => {
            let _ = writeln!(
                out,
                "\u{2714} Valid. {what} existed in this form no later than block {}, {}, on Midnight {network}.",
                chain.block_height,
                indexer::format_block_time(chain.block_time_ms)
            );
            for warning in &chain.warnings {
                let _ = writeln!(out, "\u{26a0} Note: {warning}.");
            }
            let _ = writeln!(
                out,
                "This relies on the indexer at {endpoint} reporting the chain honestly."
            );
            PROOF_VALID
        }
        Ok(indexer::Verdict::Invalid(why)) => {
            let _ = writeln!(out, "{snapshot_ok}");
            let _ = writeln!(
                err,
                "\u{2718} Not valid on Midnight {network}: {why} (indexer at {endpoint})."
            );
            PROOF_INVALID
        }
        Err(e) => {
            let _ = writeln!(out, "{snapshot_ok}");
            let _ = writeln!(err, "? Couldn't check on-chain: {e:#}");
            let _ = writeln!(
                err,
                "Try again later, or ask another indexer with --indexer <url>."
            );
            PROOF_UNCHECKED
        }
    }
}

/// `--task <id>` or `--project <id>`.
fn parse_target(args: &[String]) -> Option<Target> {
    match args
        .iter()
        .position(|a| a == "--task" || a == "--project")
        .and_then(|at| Some((args[at].as_str(), args.get(at + 1)?.parse().ok()?)))
    {
        Some(("--task", id)) => Some(Target::Task(id)),
        Some((_, id)) => Some(Target::Project(id)),
        None => None,
    }
}

/// The value after `flag`: `None` if the flag is absent, `Some(None)` if it
/// has no value.
pub fn flag_value<'a>(args: &'a [String], flag: &str) -> Option<Option<&'a str>> {
    args.iter()
        .position(|a| a == flag)
        .map(|at| args.get(at + 1).map(String::as_str))
}

fn notarize(args: &[String]) -> i32 {
    const USAGE: &str = "usage: metis notarize --dry-run --task <id> | --project <id>\n       \
                         metis notarize --task <id> | --project <id> [--out <file>]\n       \
                         metis notarize --resume\n       \
                         metis notarize --task <id> | --project <id> --dev-sidecar <main.js> --dev-config <file> [--out <file>]\n       \
                         metis notarize --task <id> | --project <id> --native --dev-config <file> [--out <file>]\n       \
                         metis notarize --native --dev-config <file> --wallet\n       \
                         metis notarize --native --dev-config <file> --register-dust\n       \
                         metis notarize --native --dev-config <file> --transfer <tNIGHT> --to <address>\n       \
                         metis notarize --native --dev-config <file> --deploy\n       \
                         metis notarize --register-dust\n       \
                         metis notarize --deploy [--on-public-network]";
    if args.iter().any(|a| a == "--resume") {
        return report(app_resume());
    }
    if args.iter().any(|a| a == "--native") {
        return native_command(args, USAGE);
    }
    if args.iter().any(|a| a == "--register-dust") {
        return report(app_register_dust());
    }
    if args.iter().any(|a| a == "--deploy") {
        return report(app_deploy(args.iter().any(|a| a == "--on-public-network")));
    }
    let Some(target) = parse_target(args) else {
        eprintln!("{USAGE}");
        return 2;
    };
    let value = |flag: &str| flag_value(args, flag);
    if let Some(sidecar) = value("--dev-sidecar") {
        let (Some(sidecar), Some(Some(config))) = (sidecar, value("--dev-config")) else {
            eprintln!("{USAGE}");
            return 2;
        };
        let out = match value("--out") {
            Some(Some(out)) => Some(out),
            Some(None) => {
                eprintln!("{USAGE}");
                return 2;
            }
            None => None,
        };
        return match dev_notarize(target, Path::new(sidecar), Path::new(config), out) {
            Ok(code) => code,
            Err(err) => {
                eprintln!("metis: {err:#}");
                1
            }
        };
    }
    if !args.iter().any(|a| a == "--dry-run" || a == "-n") {
        let out = match value("--out") {
            Some(Some(out)) => Some(out),
            Some(None) => {
                eprintln!("{USAGE}");
                return 2;
            }
            None => None,
        };
        return report(app_notarize(target, out));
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

fn report(result: anyhow::Result<i32>) -> i32 {
    result.unwrap_or_else(|err| {
        eprintln!("metis: {err:#}");
        1
    })
}

/// The app's notary, from settings.json (Notarize must be on), with the
/// backend they choose. Its events go to the returned channel.
fn app_notary() -> anyhow::Result<(Notary, std::sync::mpsc::Receiver<Event>)> {
    let settings = Settings::load();
    if !settings.notarize.enabled {
        bail!(
            "Notarize is off: turn it on in Preferences → Accounts → Midnight (settings.json: notarize.enabled)"
        );
    }
    let config = NotaryConfig::from_settings(&settings.notarize, &Store::data_dir())?;
    let (tx, rx) = std::sync::mpsc::channel();
    let tx = std::sync::Mutex::new(tx);
    let notary = Notary::for_config(
        config,
        std::sync::Arc::new(move |n| {
            if let Ok(tx) = tx.lock() {
                let _ = tx.send(n);
            }
        }),
    )?;
    Ok((notary, rx))
}

/// Record `submitted` events as they come, while `work` runs on another
/// thread, so a crash after submission still leaves the hash. Progress is
/// printed.
fn while_recording<T: Send>(
    store: &mut Store,
    events: &std::sync::mpsc::Receiver<Event>,
    work: impl FnOnce() -> T + Send,
) -> anyhow::Result<T> {
    std::thread::scope(|scope| {
        let handle = scope.spawn(work);
        loop {
            let finished = handle.is_finished();
            while let Ok(event) = events.try_recv() {
                match event {
                    Event::Submitted(s) => {
                        println!("submitted: transaction {}", s.tx_hash);
                        notarize::record_submitted(store, &s)?;
                    }
                    Event::Progress { step, .. } => println!("{}", step.label()),
                }
            }
            if finished {
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        handle
            .join()
            .map_err(|_| anyhow!("the notarize thread panicked"))
    })
}

/// The wallet status once it has caught up with the chain (balances read
/// before that may be zero), or the last status after three minutes.
fn synced_status(notary: &Notary) -> anyhow::Result<notarize::WalletStatus> {
    let deadline = Instant::now() + Duration::from_secs(180);
    loop {
        let status = notary.status()?;
        if status.synced || Instant::now() >= deadline {
            return Ok(status);
        }
        std::thread::sleep(Duration::from_secs(2));
    }
}

/// `metis notarize --task|--project` (no --dev-sidecar): the same path as
/// the app's Notarize dialog: settings, seed store, backend, records.
fn app_notarize(target: Target, out: Option<&str>) -> anyhow::Result<i32> {
    let (notary, notes) = app_notary()?;
    let config = notary.config().clone();
    let mut store =
        Store::open_default().with_context(|| format!("opening {}", Store::db_path().display()))?;
    let started = Instant::now();
    let status = synced_status(&notary)?;
    let night = status.night.map_or_else(String::new, |n| {
        format!("{} tNIGHT, ", notarize::format_amount(n, 6))
    });
    println!(
        "wallet {} on {} ({} backend): {night}{} DUST",
        status.address,
        status.network,
        notary.kind().id(),
        notarize::format_amount(status.dust, 15)
    );
    if let Some(reason) = status.not_ready_reason(config.contract_address.is_some()) {
        notary.shutdown(Duration::from_secs(30));
        bail!("not ready to notarize: {reason}");
    }
    let pending = notarize::prepare(&mut store, target, &config)?;
    println!(
        "notarization {}: commitment {} on {}",
        pending.id,
        notary::to_hex(&pending.commitment),
        config.network.id()
    );
    let commitment = pending.commitment;
    let outcome = while_recording(&mut store, &notes, || notary.notarize(&commitment))?;
    let recorded = notarize::record_outcome(&mut store, pending.id, &outcome)?;
    notary.shutdown(Duration::from_secs(30));
    let elapsed = started.elapsed().as_secs_f64();
    let code = match &recorded {
        Recorded::Confirmed { block_height, .. } => {
            println!("\u{2714} notarized in block {block_height} ({elapsed:.1} s from start)");
            0
        }
        Recorded::AwaitingLookup => {
            println!("sent; not confirmed yet. Run `metis notarize --resume` later.");
            0
        }
        Recorded::Failed(why) => {
            eprintln!("\u{2718} {why}");
            1
        }
    };
    if matches!(recorded, Recorded::Confirmed { .. }) {
        let n = store
            .notarization(pending.id)
            .context("the notarization disappeared")?;
        let path = out.map_or_else(
            || {
                let title = notary::snapshot_title(&n.snapshot).unwrap_or_default();
                let safe: String = title
                    .chars()
                    .map(|c| if c.is_alphanumeric() { c } else { '-' })
                    .take(60)
                    .collect();
                PathBuf::from(format!("{}.metis-proof.json", safe.trim_matches('-')))
            },
            PathBuf::from,
        );
        std::fs::write(&path, serde_json::to_vec_pretty(&notary::export_proof(n))?)
            .with_context(|| format!("writing {}", path.display()))?;
        println!("proof written to {}", path.display());
    }
    Ok(code)
}

/// `metis notarize --register-dust`: the Midnight page's Register for DUST,
/// with the app's settings and seed store.
fn app_register_dust() -> anyhow::Result<i32> {
    let (notary, _events) = app_notary()?;
    let status = synced_status(&notary)?;
    println!(
        "wallet {} on {} ({} backend): {}{} DUST, {} NIGHT output(s) not registered",
        status.address,
        status.network,
        notary.kind().id(),
        status.night.map_or_else(String::new, |n| format!(
            "{} tNIGHT, ",
            notarize::format_amount(n, 6)
        )),
        notarize::format_amount(status.dust, 15),
        status.unregistered_night_utxos
    );
    let result = notary.register_dust();
    notary.shutdown(Duration::from_secs(30));
    match result? {
        0 => {
            eprintln!(
                "\u{2718} Nothing to register: all NIGHT of this wallet already generates DUST. Nothing was sent."
            );
            Ok(1)
        }
        n => {
            println!(
                "\u{2714} registered {n} NIGHT output(s) for DUST; DUST builds up over the next minutes"
            );
            Ok(0)
        }
    }
}

/// `metis notarize --deploy`: deploy a notary contract from the Notarize
/// wallet and set it as the current network's contract in settings.json.
fn app_deploy(public: bool) -> anyhow::Result<i32> {
    // Refused before anything starts (no keyring, no network) on a public
    // network without the flag.
    let network = Settings::load().notarize.network;
    if let Some(why) = notarize::deploy_refusal(network, public) {
        bail!("{why}");
    }
    let (notary, _events) = app_notary()?;
    let status = synced_status(&notary)?;
    println!(
        "wallet {} on {} ({} backend): {} DUST",
        status.address,
        status.network,
        notary.kind().id(),
        notarize::format_amount(status.dust, 15)
    );
    if let Some(old) = &notary.config().contract_address {
        println!("replacing the contract set for {}: {old}", network.id());
    }
    let started = Instant::now();
    let result = notary.deploy(public);
    notary.shutdown(Duration::from_secs(30));
    let address = result?;
    let mut settings = Settings::load();
    settings.notarize.current_mut().contract_address = Some(address.clone());
    settings.save();
    println!(
        "\u{2714} deployed notary contract {address} on {} ({:.1} s); set as this network's contract in settings.json",
        network.id(),
        started.elapsed().as_secs_f64()
    );
    Ok(0)
}

/// `metis notarize --resume`: what the app does at start for unfinished
/// rows: look up submitted transactions, resend the others (when ready).
fn app_resume() -> anyhow::Result<i32> {
    let (notary, notes) = app_notary()?;
    let config = notary.config().clone();
    let mut store =
        Store::open_default().with_context(|| format!("opening {}", Store::db_path().display()))?;
    let plan = notarize::resume_plan(&store, &config, &[]);
    if plan.is_empty() {
        println!("nothing to resume");
        return Ok(0);
    }
    let mut failed = 0;
    let mut ready: Option<bool> = None;
    for step in plan {
        match step {
            ResumeStep::Lookup {
                id,
                tx_hash,
                commitment,
            } => {
                let contract = config.contract_address.clone().unwrap_or_default();
                match notarize::lookup(&config.indexer()?, &contract, &tx_hash, &commitment)? {
                    Some(tx) => {
                        notarize::record_lookup(&mut store, id, &tx)?;
                        println!(
                            "notarization {id}: \u{2714} confirmed in block {}",
                            tx.block_height.unwrap_or_default()
                        );
                    }
                    None => println!("notarization {id}: transaction {tx_hash} not in a block yet"),
                }
            }
            ResumeStep::Resubmit { id, commitment } => {
                let is_ready = match ready {
                    Some(r) => r,
                    None => {
                        let status = synced_status(&notary)?;
                        let r = status
                            .not_ready_reason(config.contract_address.is_some())
                            .is_none();
                        ready = Some(r);
                        r
                    }
                };
                if !is_ready {
                    println!("notarization {id}: not sent, the wallet isn't ready");
                    continue;
                }
                let outcome = while_recording(&mut store, &notes, || notary.notarize(&commitment))?;
                match notarize::record_outcome(&mut store, id, &outcome)? {
                    Recorded::Confirmed { block_height, .. } => {
                        println!("notarization {id}: \u{2714} confirmed in block {block_height}");
                    }
                    Recorded::AwaitingLookup => {
                        println!("notarization {id}: sent, not confirmed yet")
                    }
                    Recorded::Failed(why) => {
                        failed += 1;
                        eprintln!("notarization {id}: \u{2718} {why}");
                    }
                }
            }
        }
    }
    notary.shutdown(Duration::from_secs(30));
    Ok(i32::from(failed > 0))
}

/// `metis notarize --dev-sidecar`: the whole notarization on a local devnet,
/// through the sidecar run as a child process the way the app will (N3).
/// Stores the notarization, records its transaction, and exports the proof.
fn dev_notarize(
    target: Target,
    main_js: &Path,
    config_path: &Path,
    out: Option<&str>,
) -> anyhow::Result<i32> {
    // The file holds the seed: read it, never print it.
    let config = read_dev_config(config_path, "--dev-sidecar")?;
    let field = |key: &str| config.get(key).and_then(Value::as_str);
    let network = field("networkId").context("the dev config has no networkId")?;
    let contract = field("contractAddress")
        .context("the dev config has no contractAddress")?
        .trim_start_matches("0x")
        .to_ascii_lowercase();
    let network = network.to_string();

    let mut store =
        Store::open_default().with_context(|| format!("opening {}", Store::db_path().display()))?;
    let pending = notary::prepare_on(&mut store, target, &network, &contract)?;
    let commitment = notary::to_hex(&pending.commitment);
    println!(
        "notarization {}: commitment {commitment} on {network}, contract {contract}",
        pending.id
    );

    let started = Instant::now();
    let sidecar = Sidecar::spawn("node", main_js)?;
    let init = sidecar
        .call("init", config)?
        .map_err(|e| anyhow!("the sidecar refused init: {e}"))?;
    println!(
        "sidecar started; wallet {}",
        init.get("address").and_then(Value::as_str).unwrap_or("?")
    );
    let answer = sidecar.call("notarize", json!({ "commitment": commitment }))?;
    let elapsed = started.elapsed().as_secs_f64();
    let code = match answer {
        Ok(r) if r.get("alreadyNotarized") == Some(&Value::Bool(true)) => {
            let why = "already notarized; the sidecar knows no transaction for it";
            store.update_notarization(
                pending.id,
                NotarizationStatus::Failed,
                &NotarizationTx::default(),
                Some(why),
            )?;
            eprintln!("\u{2718} {why}");
            1
        }
        Ok(r) => {
            let tx = NotarizationTx {
                tx_hash: r.get("txHash").and_then(Value::as_str).map(str::to_string),
                block_height: r.get("blockHeight").and_then(Value::as_i64),
                block_time_ms: r.get("blockTimeMs").and_then(Value::as_i64),
            };
            let (Some(hash), Some(height)) = (tx.tx_hash.clone(), tx.block_height) else {
                bail!("the sidecar's answer has no txHash or blockHeight: {r}");
            };
            store.update_notarization(pending.id, NotarizationStatus::Confirmed, &tx, None)?;
            println!(
                "\u{2714} notarized in block {height}, transaction {hash} ({elapsed:.1} s from start)"
            );
            0
        }
        Err(e) => {
            store.update_notarization(
                pending.id,
                NotarizationStatus::Failed,
                &NotarizationTx::default(),
                Some(&e.to_string()),
            )?;
            eprintln!("\u{2718} notarize failed: {e}");
            1
        }
    };
    if let Err(e) = sidecar.shutdown(Duration::from_secs(30)) {
        eprintln!("metis: stopping the sidecar: {e:#}");
    }
    write_proof(&store, pending.id, out)?;
    Ok(code)
}

/// Export notarization `id`'s proof to `out` (default
/// `notarization-<id>.metis-proof.json`).
fn write_proof(store: &Store, id: crate::store::Id, out: Option<&str>) -> anyhow::Result<()> {
    let n = store
        .notarization(id)
        .context("the notarization disappeared")?;
    let path = out.map_or_else(
        || PathBuf::from(format!("notarization-{id}.metis-proof.json")),
        PathBuf::from,
    );
    let proof = serde_json::to_vec_pretty(&notary::export_proof(n))?;
    std::fs::write(&path, proof).with_context(|| format!("writing {}", path.display()))?;
    println!("proof written to {}", path.display());
    Ok(())
}

/// Read a dev config (it holds the seed: read it, never print it) and refuse
/// anything but the local devnet.
fn read_dev_config(config_path: &Path, flag: &str) -> anyhow::Result<Value> {
    read_dev_config_on(config_path, flag, false)
}

/// [`read_dev_config`], allowing Preview or Preprod when `public` (the user
/// passed `--on-public-network`).
pub fn read_dev_config_on(config_path: &Path, flag: &str, public: bool) -> anyhow::Result<Value> {
    let config: Value = serde_json::from_slice(
        &std::fs::read(config_path)
            .with_context(|| format!("reading {}", config_path.display()))?,
    )
    .with_context(|| format!("{} is not JSON", config_path.display()))?;
    let network = config
        .get("networkId")
        .and_then(Value::as_str)
        .context("the dev config has no networkId")?;
    let public_ok = public && matches!(network, "preview" | "preprod");
    if network != "undeployed" && !public_ok {
        bail!(
            "{flag} is for the local devnet only (networkId \"undeployed\"), not {network:?}; \
             pass --on-public-network to use it on preview or preprod"
        );
    }
    Ok(config)
}

#[cfg(not(feature = "native"))]
fn native_command(_args: &[String], _usage: &str) -> i32 {
    eprintln!(
        "metis: --native needs a build with the `native` feature \
         (the default; this one was built without it)"
    );
    2
}

/// `metis notarize --native`: option B on a local devnet.
#[cfg(feature = "native")]
fn native_command(args: &[String], usage: &str) -> i32 {
    let Some(Some(config_path)) = flag_value(args, "--dev-config") else {
        eprintln!("{usage}");
        return 2;
    };
    let public = args.iter().any(|a| a == "--on-public-network");
    let config = match read_dev_config_on(Path::new(config_path), "--native", public)
        .and_then(|c| crate::native::Config::from_json(&c))
    {
        Ok(mut c) => {
            // The wallet's chain state is kept under the data dir between runs.
            c.state_dir = Some(crate::native::state_dir(
                &Store::data_dir(),
                &c.endpoints.network_id,
            ));
            c
        }
        Err(err) => {
            eprintln!("metis: {err:#}");
            return 1;
        }
    };
    if args.iter().any(|a| a == "--wallet") {
        return match crate::native::wallet(&config) {
            Ok(w) => {
                println!("wallet      {}", w.address);
                println!("dust key    {}", w.dust_public);
                println!(
                    "NIGHT       {} STAR ({} tNIGHT) in {} outputs, {} not registered for DUST",
                    w.night_balance,
                    notarize::format_amount(w.night_balance, 6),
                    w.night_utxos,
                    w.night_unregistered
                );
                println!(
                    "DUST        {} SPECK in {} outputs ({} DUST events, block {})",
                    w.dust_balance, w.dust_utxos, w.dust_events, w.tip_height
                );
                0
            }
            Err(err) => {
                eprintln!("metis: {err:#}");
                1
            }
        };
    }
    if args.iter().any(|a| a == "--register-dust") {
        return native_register(&config);
    }
    if args.iter().any(|a| a == "--deploy") {
        let started = Instant::now();
        return match crate::native::deploy(&config, |line| println!("{line}")) {
            Ok(d) => {
                let t = &d.landed.timings;
                println!(
                    "\u{2714} deployed notary contract {} in block {}, transaction {} ({:.1} s from start)",
                    d.address,
                    d.landed.block_height,
                    d.landed.tx_hash,
                    started.elapsed().as_secs_f64()
                );
                println!(
                    "timings ms: build {}, prove {}, submit {}, inclusion {}; fee {} SPECK (indexer: {})",
                    t.build_ms,
                    t.prove_ms,
                    t.submit_ms,
                    t.inclusion_ms,
                    d.landed.fee,
                    d.landed.fee_reported.as_deref().unwrap_or("?")
                );
                0
            }
            Err(err) => {
                eprintln!("metis: {err:#}");
                1
            }
        };
    }
    if let Some(amount) = flag_value(args, "--transfer") {
        let (Some(amount), Some(Some(to))) = (amount, flag_value(args, "--to")) else {
            eprintln!("{usage}");
            return 2;
        };
        let amount = match parse_night(amount) {
            Ok(a) => a,
            Err(err) => {
                eprintln!("metis: {err:#}");
                return 2;
            }
        };
        let request = crate::native::TransferRequest {
            to: to.to_string(),
            amount,
        };
        return match crate::native::transfer(&config, &request, |line| println!("{line}")) {
            Ok(landed) => {
                println!(
                    "\u{2714} sent {} tNIGHT to {to} in block {}, transaction {}; fee {} SPECK (indexer: {})",
                    notarize::format_amount(amount, 6),
                    landed.block_height,
                    landed.tx_hash,
                    landed.fee,
                    landed.fee_reported.as_deref().unwrap_or("?")
                );
                0
            }
            Err(err) => {
                eprintln!("metis: {err:#}");
                1
            }
        };
    }
    let target = match flag_value(args, "--habit-week") {
        // A week of habits (docs/HABITS.md §9.1); `--habit <id>` picks the
        // habit whose proof is written.
        Some(Some(week)) => {
            let Ok(start) = chrono::NaiveDate::parse_from_str(week, "%Y-%m-%d") else {
                eprintln!("metis: --habit-week takes YYYY-MM-DD");
                return 2;
            };
            let habit = flag_value(args, "--habit")
                .flatten()
                .and_then(|h| h.parse().ok());
            DevTarget::HabitWeek { start, habit }
        }
        Some(None) => {
            eprintln!("{usage}");
            return 2;
        }
        None => match parse_target(args) {
            Some(t) => DevTarget::Notary(t),
            None => {
                eprintln!("{usage}");
                return 2;
            }
        },
    };
    let out = match flag_value(args, "--out") {
        Some(Some(out)) => Some(out),
        Some(None) => {
            eprintln!("{usage}");
            return 2;
        }
        None => None,
    };
    match dev_notarize_native(target, &config, out) {
        Ok(code) => code,
        Err(err) => {
            eprintln!("metis: {err:#}");
            1
        }
    }
}

/// `--native --register-dust`: register the wallet's NIGHT for DUST.
#[cfg(feature = "native")]
fn native_register(config: &crate::native::Config) -> i32 {
    use crate::native::Failure;

    let started = Instant::now();
    match crate::native::register(config, |line| println!("{line}")) {
        Ok(r) => {
            let t = &r.landed.timings;
            println!(
                "\u{2714} registered {} NIGHT output(s) for DUST in block {}, transaction {} \
                 ({:.1} s from start)",
                r.utxos,
                r.landed.block_height,
                r.landed.tx_hash,
                started.elapsed().as_secs_f64()
            );
            println!(
                "timings ms: build {}, prove {}, submit {}, inclusion {}; fee {} SPECK (indexer: {}), \
                 claimed from the NIGHT's own DUST: up to {} SPECK{}",
                t.build_ms,
                t.prove_ms,
                t.submit_ms,
                t.inclusion_ms,
                r.landed.fee,
                r.landed.fee_reported.as_deref().unwrap_or("?"),
                r.allow_fee_payment,
                if r.paid_with_dust {
                    ", the rest from the wallet's DUST"
                } else {
                    ""
                }
            );
            0
        }
        Err(err) => {
            match crate::native::failure(&err) {
                Some(Failure::AlreadyRegistered { utxos }) => eprintln!(
                    "\u{2718} Already registered: all {utxos} NIGHT output(s) of this wallet generate DUST. \
                     Nothing was sent."
                ),
                Some(Failure::NoNight) => eprintln!(
                    "\u{2718} This wallet has no tNIGHT to register for DUST. Send it some first."
                ),
                Some(Failure::DustNotYet { wait_secs, .. }) => {
                    eprintln!("\u{2718} Not yet: {err:#}. Nothing was sent. (wait {wait_secs} s)")
                }
                _ => eprintln!("metis: {err:#}"),
            }
            1
        }
    }
}

/// tNIGHT as typed (`12`, `0.5`) in STAR (6 decimals).
#[cfg_attr(not(feature = "native"), allow(dead_code))]
pub fn parse_night(text: &str) -> anyhow::Result<u128> {
    let bad = || anyhow!("{text:?} is not an amount of tNIGHT (up to 6 decimals)");
    let (whole, frac) = text.trim().split_once('.').unwrap_or((text.trim(), ""));
    if whole.is_empty() && frac.is_empty()
        || frac.len() > 6
        || !whole
            .chars()
            .chain(frac.chars())
            .all(|c| c.is_ascii_digit())
    {
        return Err(bad());
    }
    let whole: u128 = if whole.is_empty() {
        0
    } else {
        whole.parse().map_err(|_| bad())?
    };
    let frac: u128 = format!("{frac:0<6}").parse().map_err(|_| bad())?;
    let star = whole
        .checked_mul(1_000_000)
        .and_then(|w| w.checked_add(frac))
        .ok_or_else(bad)?;
    if star == 0 {
        bail!("the amount must be more than 0");
    }
    Ok(star)
}

/// Like [`dev_notarize`], with the in-process Rust path instead of the sidecar.
/// What a dev notarization freezes.
#[cfg(feature = "native")]
enum DevTarget {
    Notary(Target),
    HabitWeek {
        start: chrono::NaiveDate,
        habit: Option<crate::store::Id>,
    },
}

#[cfg(feature = "native")]
fn dev_notarize_native(
    target: DevTarget,
    config: &crate::native::Config,
    out: Option<&str>,
) -> anyhow::Result<i32> {
    use crate::native::Outcome;

    let contract = notary::to_hex(
        &config
            .contract
            .context("the dev config has no contractAddress")?,
    );
    let mut store =
        Store::open_default().with_context(|| format!("opening {}", Store::db_path().display()))?;
    let network = &config.endpoints.network_id;
    let pending = match &target {
        DevTarget::Notary(t) => notary::prepare_on(&mut store, *t, network, &contract)?,
        DevTarget::HabitWeek { start, .. } => {
            let sow = Settings::load().start_week;
            store.prepare_habit_seal(*start, sow, network, &contract)?
        }
    };
    println!(
        "notarization {}: commitment {} on {network}, contract {contract}",
        pending.id,
        notary::to_hex(&pending.commitment),
    );
    let started = Instant::now();
    let result = crate::native::notarize(config, pending.commitment, |line| println!("{line}"));
    let elapsed = started.elapsed().as_secs_f64();
    let code = match result {
        Ok(Outcome::Included {
            tx_hash,
            block_height,
            block_time_ms,
            fee,
            fee_reported,
            timings,
        }) => {
            let tx = NotarizationTx {
                tx_hash: Some(tx_hash.clone()),
                block_height: Some(block_height),
                block_time_ms: Some(block_time_ms),
            };
            store.update_notarization(pending.id, NotarizationStatus::Confirmed, &tx, None)?;
            println!(
                "\u{2714} notarized in block {block_height}, transaction {tx_hash} ({elapsed:.1} s from start)"
            );
            println!(
                "timings ms: sync {}, build {}, prove {}, submit {}, inclusion {}; \
                 fee {fee} SPECK (indexer: {})",
                timings.sync_ms,
                timings.build_ms,
                timings.prove_ms,
                timings.submit_ms,
                timings.inclusion_ms,
                fee_reported.as_deref().unwrap_or("?")
            );
            0
        }
        Ok(Outcome::LostRace {
            winner_tx,
            block_height,
            block_time_ms,
            ours,
            our_fee_reported,
        }) => {
            let tx = NotarizationTx {
                tx_hash: Some(winner_tx.clone()),
                block_height: Some(block_height),
                block_time_ms: Some(block_time_ms),
            };
            store.update_notarization(pending.id, NotarizationStatus::Confirmed, &tx, None)?;
            println!(
                "\u{2714} already notarized by transaction {winner_tx} in block {block_height}, which \
                 landed first; {}",
                match ours {
                    Some(ours) => format!(
                        "this run's transaction {ours} failed on-chain and its fee was paid ({} SPECK)",
                        our_fee_reported.as_deref().unwrap_or("?")
                    ),
                    None => "the node refused this run's transaction, so no fee was paid".into(),
                }
            );
            0
        }
        Ok(Outcome::AlreadyNotarized) => {
            let why = "already notarized; Metis knows no transaction for it";
            store.update_notarization(
                pending.id,
                NotarizationStatus::Failed,
                &NotarizationTx::default(),
                Some(why),
            )?;
            eprintln!("\u{2718} {why}");
            1
        }
        Err(e) => {
            store.update_notarization(
                pending.id,
                NotarizationStatus::Failed,
                &NotarizationTx::default(),
                Some(&format!("{e:#}")),
            )?;
            eprintln!("\u{2718} notarize failed: {e:#}");
            1
        }
    };
    match target {
        DevTarget::HabitWeek {
            start,
            habit: Some(habit),
        } => {
            let (seal, n) = store.habit_seal(start).context("the seal disappeared")?;
            let proof = crate::habit_seal::export_habit_proof(&seal, n, habit)?;
            let path = PathBuf::from(out.unwrap_or("habit.metis-proof.json"));
            std::fs::write(&path, serde_json::to_vec_pretty(&proof)?)
                .with_context(|| format!("writing {}", path.display()))?;
            println!("habit proof written to {}", path.display());
        }
        _ => write_proof(&store, pending.id, out)?,
    }
    Ok(code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::indexer::tests::{CONTRACT, KNOWN, TX, fake_indexer, reply, state_with};
    use crate::notary::{commitment, digest, to_base64, to_hex};

    const TIME_MS: i64 = 1_795_059_852_000;

    /// A valid on-chain proof file of a "Ship v1" task, written to a temp file.
    fn proof_file(name: &str, edit: impl FnOnce(&mut ProofFile)) -> (PathBuf, [u8; 32]) {
        let snapshot =
            br#"{"kind":"task","schema":"metis.snapshot.v1","task":{"content":"Ship v1"}}"#;
        let salt = [7u8; 32];
        let c = commitment(&salt, &digest(snapshot));
        let mut proof = ProofFile {
            format: notary::PROOF_FORMAT.into(),
            network: Some("preview".into()),
            contract: Some(CONTRACT.into()),
            tx_hash: Some(TX.into()),
            block_height: Some(179_926),
            block_time_ms: Some(TIME_MS),
            salt: to_hex(&salt),
            domain: notary::DOMAIN_STR.into(),
            commitment: to_hex(&c),
            snapshot: to_base64(snapshot),
            readme: None,
            habit: None,
        };
        edit(&mut proof);
        let dir = std::env::temp_dir().join(format!("metis-verify-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{name}.metis-proof.json"));
        std::fs::write(&path, serde_json::to_vec(&proof).unwrap()).unwrap();
        (path, c)
    }

    /// Run `metis verify-proof <args…>`: exit code, stdout, stderr.
    fn run(args: &[&str]) -> (i32, String, String) {
        let args: Vec<String> = args.iter().map(ToString::to_string).collect();
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = verify_proof_to(&args, &mut out, &mut err);
        (
            code,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    }

    #[test]
    fn verify_proof_end_to_end() {
        let (path, c) = proof_file("valid", |_| {});
        let (url, seen) = fake_indexer(200, reply(CONTRACT, TX, &state_with(c), TIME_MS));
        let (code, out, err) = run(&["--indexer", &url, path.to_str().unwrap()]);
        assert_eq!(code, 0, "{out}{err}");
        let host = url.split('/').nth(2).unwrap();
        assert_eq!(
            out,
            format!(
                "\u{2714} Valid. \"Ship v1\" (task) existed in this form no later than block 179926, \
                 19 Nov 2026 03:44 UTC, on Midnight preview.\n\
                 This relies on the indexer at {host} reporting the chain honestly.\n"
            )
        );
        assert_eq!(err, "");
        assert_eq!(seen.recv().unwrap().body["variables"]["hash"], TX);
    }

    #[test]
    fn verify_proof_warns_about_recorded_block() {
        let (path, c) = proof_file("stale", |p| p.block_height = Some(1));
        let (url, _seen) = fake_indexer(200, reply(CONTRACT, TX, &state_with(c), TIME_MS));
        let (code, out, _) = run(&["--indexer", &url, path.to_str().unwrap()]);
        assert_eq!(code, 0);
        assert!(out.contains("block 179926"), "{out}");
        assert!(
            out.contains("Note: the proof records block 1, but the indexer puts"),
            "{out}"
        );
    }

    #[test]
    fn verify_proof_not_on_chain() {
        let (path, _) = proof_file("absent", |_| {});
        // The commitment isn't in state_known.hex.
        let (url, _seen) = fake_indexer(200, reply(CONTRACT, TX, KNOWN, TIME_MS));
        let (code, out, err) = run(&["--indexer", &url, path.to_str().unwrap()]);
        assert_eq!(code, 1, "{out}{err}");
        assert!(
            out.starts_with("\u{2714} Snapshot matches commitment"),
            "{out}"
        );
        assert!(
            err.contains("Not valid on Midnight preview: the commitment is not in contract"),
            "{err}"
        );

        let (url, _seen) = fake_indexer(200, r#"{"data":{"contractAction":null}}"#.into());
        let (code, _, err) = run(&["--indexer", &url, path.to_str().unwrap()]);
        assert_eq!(code, 1);
        assert!(err.contains("the indexer has no transaction"), "{err}");
    }

    #[test]
    fn verify_proof_indexer_trouble_is_exit_3() {
        let (path, _) = proof_file("trouble", |_| {});
        let p = path.to_str().unwrap();
        for (status, body, expect) in [
            (500, "boom".to_string(), "answered HTTP 500: boom"),
            (
                200,
                r#"{"errors":[{"message":"rate limited"}]}"#.to_string(),
                "query failed: rate limited",
            ),
            (
                200,
                reply(&"99".repeat(32), TX, KNOWN, TIME_MS),
                "answered for contract 9999",
            ),
        ] {
            let (url, _seen) = fake_indexer(status, body);
            let (code, _, err) = run(&["--indexer", &url, p]);
            assert_eq!(code, 3, "{err}");
            assert!(err.contains(expect), "{err}");
            assert!(err.contains("--indexer <url>"), "{err}");
        }
    }

    #[test]
    fn verify_proof_offline_and_incomplete_files() {
        let (path, _) = proof_file("offline", |p| p.network = Some("mainnet".into()));
        let p = path.to_str().unwrap();
        // --offline never asks anyone, whatever the network.
        let (code, out, _) = run(&["--offline", p]);
        assert_eq!(code, 0);
        assert!(
            out.ends_with("On-chain check: skipped (--offline)\n"),
            "{out}"
        );
        // An unknown network can't be checked without --indexer.
        let (code, _, err) = run(&[p]);
        assert_eq!(code, 3);
        assert!(err.contains("unknown network \"mainnet\""), "{err}");

        let (path, _) = proof_file("pending", |p| p.tx_hash = None);
        let (code, out, err) = run(&[path.to_str().unwrap()]);
        assert_eq!(code, 1);
        assert!(out.starts_with("\u{2714} Snapshot matches"), "{out}");
        assert!(err.contains("not submitted"), "{err}");
        let (path, _) = proof_file("nocontract", |p| p.contract = None);
        let (code, _, err) = run(&[path.to_str().unwrap()]);
        assert_eq!(code, 1);
        assert!(err.contains("no contract address"), "{err}");

        let (path, _) = proof_file("tampered", |p| p.salt = to_hex(&[1u8; 32]));
        let (code, _, err) = run(&["--offline", path.to_str().unwrap()]);
        assert_eq!(code, 1);
        assert!(err.contains("don't match the commitment"), "{err}");
    }

    #[test]
    fn verify_proof_usage() {
        assert_eq!(run(&[]).0, 2);
        assert_eq!(run(&["a", "b"]).0, 2);
        assert_eq!(run(&["--indexer"]).0, 2);
        assert_eq!(run(&["x.json", "--indexer"]).0, 2);
        assert_eq!(run(&["--bogus", "x.json"]).0, 2);
        assert_eq!(run(&["/nonexistent/x.json"]).0, 1);
    }

    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(ToString::to_string).collect()
    }

    #[test]
    fn notarize_flags() {
        assert!(matches!(
            parse_target(&strings(&["--task", "7"])),
            Some(Target::Task(7))
        ));
        assert!(matches!(
            parse_target(&strings(&["--native", "--project", "3"])),
            Some(Target::Project(3))
        ));
        assert!(parse_target(&strings(&["--task"])).is_none());
        assert!(parse_target(&strings(&["--task", "x"])).is_none());
        let args = strings(&["--out", "f", "--dev-config"]);
        assert_eq!(flag_value(&args, "--out"), Some(Some("f")));
        assert_eq!(flag_value(&args, "--dev-config"), Some(None));
        assert_eq!(flag_value(&args, "--wallet"), None);
    }

    #[test]
    fn dev_config_is_devnet_only() {
        let dir = std::env::temp_dir().join(format!("metis-devcfg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("c.json");
        std::fs::write(&path, r#"{"networkId":"preview","seed":"00"}"#).unwrap();
        let err = read_dev_config(&path, "--native").unwrap_err().to_string();
        assert!(
            err.contains("local devnet only") && err.contains("--native"),
            "{err}"
        );
        std::fs::write(&path, r#"{"networkId":"undeployed"}"#).unwrap();
        assert!(read_dev_config(&path, "--native").is_ok());
        std::fs::write(&path, "nope").unwrap();
        assert!(read_dev_config(&path, "--native").is_err());
        assert!(read_dev_config(&dir.join("missing.json"), "--native").is_err());
        // Preview only with the explicit flag; never an unknown network.
        std::fs::write(&path, r#"{"networkId":"preview","seed":"00"}"#).unwrap();
        assert!(read_dev_config(&path, "--native").is_err());
        assert!(read_dev_config_on(&path, "--native", true).is_ok());
        std::fs::write(&path, r#"{"networkId":"mainnet","seed":"00"}"#).unwrap();
        assert!(read_dev_config_on(&path, "--native", true).is_err());
    }

    #[test]
    fn night_amounts() {
        assert_eq!(parse_night("12").unwrap(), 12_000_000);
        assert_eq!(parse_night("0.5").unwrap(), 500_000);
        assert_eq!(parse_night(".000001").unwrap(), 1);
        assert_eq!(parse_night("2000").unwrap(), 2_000_000_000);
        for bad in ["", ".", "1.2345678", "-1", "1e3", "0", "abc"] {
            assert!(parse_night(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn native_usage() {
        // No --dev-config: usage error, whether or not the feature is built.
        assert_eq!(notarize(&strings(&["--native", "--task", "1"])), 2);
        assert_eq!(notarize(&strings(&["--native", "--dev-config"])), 2);
    }
}
