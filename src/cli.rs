//! Command-line entry points, so imports and restores work without the GUI
//! (and without a desktop file-picker portal).
//!
//! ```text
//! metis import-planify [--dry-run] [--replace|--skip-existing] <file>...
//! metis restore [--yes] <file>                 Metis backup (asks; current data backed up first)
//! metis backup                                 write a backup now
//! metis verify-proof [--offline] [--indexer <url>] <file>   check a .metis-proof.json file
//! metis notarize --dry-run --task <id>|--project <id>
//! metis notarize --task <id>|--project <id> --dev-sidecar <main.js> --dev-config <file> [--out <file>]
//! metis notarize --task <id>|--project <id> --browser --network <id> --contract <hex> [options]
//! ```

use std::io::{BufRead as _, IsTerminal as _, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context as _, anyhow, bail};
use serde_json::{Value, json};

use crate::connector::{self, Confirmation, Event, PageFiles, SessionInfo};
use crate::import::{FileKind, OnExisting, detect_file, read_planify_file};
use crate::indexer;
use crate::notary::{self, ProofFile, Target};
use crate::settings::Settings;
use crate::sidecar::Sidecar;
use crate::store::{NotarizationStatus, NotarizationTx, Store};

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
  metis verify-proof [options] <file>         check a .metis-proof.json notarization proof: the file,
                                              then on-chain through the network's public indexer
        --offline         check the file only; don't contact the indexer
        --indexer <url>   use this indexer GraphQL URL instead of the network's default
                          (preprod needs METIS_BLOCKFROST_TOKEN unless --indexer is given)
        exit status: 0 valid, 1 not valid or not found, 3 couldn't check (network or indexer trouble)
  metis notarize --dry-run --task <id> | --project <id>
                                              show the snapshot and a commitment for it
                                              (nothing is stored or sent)
  metis --help | --version

Development (local Midnight devnet only, see docs/NOTARIZE.md):
  metis notarize --task <id> | --project <id> --dev-sidecar <main.js> --dev-config <file> [--out <file>]
                                              notarize through the sidecar and export the proof
        --dev-sidecar     the built sidecar (midnight/sidecar/dist/main.js), run with `node`
        --dev-config      JSON file with the sidecar's init parameters, seed included;
                          networkId must be \"undeployed\"
        --out <file>      where to write the proof (default notarization-<id>.metis-proof.json)
  metis notarize --task <id> | --project <id> --browser --network <id> --contract <hex> [options]
                                              notarize through a browser wallet (Lace): Metis serves a
                                              page on 127.0.0.1 and opens it; the wallet proves, pays
                                              and submits; Metis checks the result with the indexer
        --network <id>    the network the wallet must be on (undeployed, preview, preprod)
        --contract <hex>  the notary contract address
        --indexer <url>   indexer GraphQL URL for the check (default: the network's)
        --timeout <secs>  how long to wait for the page (default 600)
        --no-open         print the page's URL instead of opening the browser
        --page-dir <dir>  the built page (default: $METIS_CONNECTOR_DIR, else midnight/connector/dist)
        --out <file>      where to write the proof (default notarization-<id>.metis-proof.json)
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
fn verify_proof_to(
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

fn notarize(args: &[String]) -> i32 {
    const USAGE: &str = "usage: metis notarize --dry-run --task <id> | --project <id>\n       \
                         metis notarize --task <id> | --project <id> --dev-sidecar <main.js> --dev-config <file> [--out <file>]\n       \
                         metis notarize --task <id> | --project <id> --browser --network <id> --contract <hex> \
                         [--indexer <url>] [--timeout <secs>] [--no-open] [--page-dir <dir>] [--out <file>]";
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
    let value = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .map(|at| args.get(at + 1).map(String::as_str))
    };
    if args.iter().any(|a| a == "--browser") {
        let mut opts = BrowserOptions {
            open: !args.iter().any(|a| a == "--no-open"),
            ..BrowserOptions::default()
        };
        for (flag, slot) in [
            ("--network", &mut opts.network),
            ("--contract", &mut opts.contract),
            ("--indexer", &mut opts.indexer),
            ("--page-dir", &mut opts.page_dir),
            ("--out", &mut opts.out),
            ("--timeout", &mut opts.timeout),
        ] {
            match value(flag) {
                Some(Some(v)) if !v.starts_with("--") => *slot = Some(v.to_string()),
                Some(_) => {
                    eprintln!("{flag} needs a value\n{USAGE}");
                    return 2;
                }
                None => {}
            }
        }
        return match browser_notarize(target, &opts) {
            Ok(code) => code,
            Err(err) => {
                eprintln!("metis: {err:#}");
                1
            }
        };
    }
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
        eprintln!(
            "notarizing from the app comes in phase N3; for now there is --dry-run, \
             and --dev-sidecar on a local devnet"
        );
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
    let config: Value = serde_json::from_slice(
        &std::fs::read(config_path)
            .with_context(|| format!("reading {}", config_path.display()))?,
    )
    .with_context(|| format!("{} is not JSON", config_path.display()))?;
    let field = |key: &str| config.get(key).and_then(Value::as_str);
    let network = field("networkId").context("the dev config has no networkId")?;
    if network != "undeployed" {
        bail!(
            "--dev-sidecar is for the local devnet only (networkId \"undeployed\"), not {network:?}"
        );
    }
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
    let mut sidecar = Sidecar::spawn("node", main_js)?;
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

    let n = store
        .notarization(pending.id)
        .context("the notarization disappeared")?;
    let path = out.map_or_else(
        || PathBuf::from(format!("notarization-{}.metis-proof.json", pending.id)),
        PathBuf::from,
    );
    let proof = serde_json::to_vec_pretty(&notary::export_proof(n))?;
    std::fs::write(&path, proof).with_context(|| format!("writing {}", path.display()))?;
    println!("proof written to {}", path.display());
    Ok(code)
}

#[derive(Default)]
struct BrowserOptions {
    network: Option<String>,
    contract: Option<String>,
    indexer: Option<String>,
    page_dir: Option<String>,
    out: Option<String>,
    timeout: Option<String>,
    open: bool,
}

/// How long a closed page may take to come back (a reload) before Metis gives up.
const PAGE_GONE_GRACE: Duration = Duration::from_secs(15);
/// After the page is done (or gone after submitting), how long the indexer
/// may take to show the transaction.
const CONFIRM_TIMEOUT: Duration = Duration::from_secs(180);

/// `metis notarize --browser`: Option D. Metis stores the notarization,
/// serves the notarize page on 127.0.0.1, opens the browser and waits for
/// the page's reports. The wallet proves, pays and submits; Metis records the
/// transaction, then confirms it with the indexer before marking it confirmed.
fn browser_notarize(target: Target, opts: &BrowserOptions) -> anyhow::Result<i32> {
    let network = opts
        .network
        .as_deref()
        .context("--browser needs --network <id> (undeployed, preview or preprod)")?;
    if network.is_empty()
        || !network
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        bail!("--network {network:?} is not a network id");
    }
    let contract = opts
        .contract
        .as_deref()
        .context("--browser needs --contract <hex address>")?
        .trim_start_matches("0x")
        .to_ascii_lowercase();
    notary::from_hex32(&contract).context("--contract must be a 32-byte hex address")?;
    let endpoint = match &opts.indexer {
        Some(url) => indexer::Endpoint::custom(url)?,
        None => indexer::Endpoint::for_network(network)?,
    };
    let timeout = match &opts.timeout {
        Some(t) => Duration::from_secs(
            t.parse::<u64>()
                .ok()
                .filter(|s| (1..=24 * 3600).contains(s))
                .context("--timeout must be a number of seconds")?,
        ),
        None => Duration::from_secs(600),
    };
    let page_dir = PageFiles::locate(opts.page_dir.as_deref().map(Path::new));
    let page = PageFiles::load(&page_dir)?;

    let mut store =
        Store::open_default().with_context(|| format!("opening {}", Store::db_path().display()))?;
    let pending = notary::prepare_on(&mut store, target, network, &contract)?;
    let row = store
        .notarization(pending.id)
        .context("the notarization disappeared")?;
    let what = notary::verify_offline(&notary::export_proof(row))?;
    println!(
        "notarization {}: commitment {} on {network}, contract {contract}",
        pending.id,
        notary::to_hex(&pending.commitment)
    );

    let started = Instant::now();
    let deadline = started + timeout;
    let deadline_ms = chrono::Utc::now().timestamp_millis()
        + i64::try_from(timeout.as_millis()).unwrap_or(i64::MAX);
    let server = connector::Server::start(
        page,
        &SessionInfo {
            network: network.to_string(),
            contract: contract.clone(),
            commitment: pending.commitment,
            title: what.title.clone(),
            kind: what.kind.as_str().to_string(),
            deadline_ms,
        },
    )?;
    let url = server.url();
    // The URL holds the session token: printed for --no-open (and as a fallback), never logged elsewhere.
    if opts.open {
        match connector::open_browser(&url) {
            Ok(()) => println!(
                "opened the notarize page in your browser (waiting up to {} s)",
                timeout.as_secs()
            ),
            Err(e) => println!("couldn't open a browser ({e:#}); open this page yourself:"),
        }
    } else {
        println!(
            "open this page in a browser with a Midnight wallet (waiting up to {} s):",
            timeout.as_secs()
        );
    }
    println!("page {url}");
    let _ = std::io::stdout().flush();

    let fail = |store: &mut Store, why: &str| -> anyhow::Result<()> {
        store.update_notarization(
            pending.id,
            NotarizationStatus::Failed,
            &NotarizationTx::default(),
            Some(why),
        )
    };
    // The transaction to look up: the page's final word if it has one,
    // else the hash it announced before submitting.
    let mut submitted: Option<String> = None;
    let mut done: Option<String> = None;
    let mut gone_since: Option<Instant> = None;
    let mut outcome: Option<(i32, String)> = None;
    while done.is_none() && outcome.is_none() {
        let now = Instant::now();
        if now >= deadline {
            if submitted.is_some() {
                println!(
                    "stopped waiting for the page; checking the submitted transaction with the indexer"
                );
                break;
            }
            outcome = Some((
                1,
                format!(
                    "timed out after {} s: the page never sent a transaction",
                    timeout.as_secs()
                ),
            ));
            break;
        }
        if let Some(since) = gone_since
            && now.duration_since(since) >= PAGE_GONE_GRACE
        {
            if submitted.is_some() {
                println!(
                    "the page was closed after submitting; checking the transaction with the indexer"
                );
                break;
            }
            outcome = Some((
                1,
                "the page was closed before a transaction was sent".to_string(),
            ));
            break;
        }
        let Some(event) = server.next_event(Duration::from_millis(250).min(deadline - now)) else {
            continue;
        };
        match event {
            Event::Opened => {
                gone_since = None;
                println!("page opened");
            }
            Event::Status { phase, message } => println!("page: [{phase}] {message}"),
            Event::Submitting { tx_hash, tx_id } => {
                store.update_notarization(
                    pending.id,
                    NotarizationStatus::Submitted,
                    &NotarizationTx {
                        tx_hash: Some(tx_hash.clone()),
                        ..NotarizationTx::default()
                    },
                    None,
                )?;
                println!("page: submitting transaction {tx_hash} (id {tx_id})");
                submitted = Some(tx_hash);
            }
            Event::Done {
                tx_hash,
                block_height,
                ..
            } => {
                println!("page: transaction {tx_hash} is in block {block_height}");
                done = Some(tx_hash);
            }
            Event::Failed { code, message } => {
                eprintln!("page: \u{2718} {message} ({code})");
                if submitted.is_some() {
                    println!(
                        "the page failed after submitting; checking the transaction with the indexer"
                    );
                    break;
                }
                outcome = Some((1, format!("{message} ({code})")));
            }
            Event::Closed => {
                println!("page closed or reloading");
                gone_since = Some(Instant::now());
            }
        }
    }
    server.finish();
    drop(server);

    let code = match (outcome, done.or(submitted)) {
        (Some((code, why)), _) => {
            fail(&mut store, &why)?;
            eprintln!("\u{2718} not notarized: {why}");
            code
        }
        (None, None) => unreachable!("the loop ends with an outcome or a transaction"),
        (None, Some(tx_hash)) => {
            println!("checking transaction {tx_hash} with the indexer at {endpoint}…");
            match connector::confirm(
                &endpoint,
                &contract,
                &tx_hash,
                &pending.commitment,
                Instant::now() + CONFIRM_TIMEOUT,
                Duration::from_secs(2),
            ) {
                Confirmation::Confirmed {
                    tx_hash,
                    block_height,
                    block_time_ms,
                } => {
                    store.update_notarization(
                        pending.id,
                        NotarizationStatus::Confirmed,
                        &NotarizationTx {
                            tx_hash: Some(tx_hash.clone()),
                            block_height: Some(block_height),
                            block_time_ms: Some(block_time_ms),
                        },
                        None,
                    )?;
                    println!(
                        "\u{2714} notarized in block {block_height} ({}), transaction {tx_hash}; confirmed by the indexer ({:.1} s from start)",
                        indexer::format_block_time(block_time_ms),
                        started.elapsed().as_secs_f64()
                    );
                    0
                }
                Confirmation::Rejected(why) => {
                    store.update_notarization(
                        pending.id,
                        NotarizationStatus::Failed,
                        &NotarizationTx {
                            tx_hash: Some(tx_hash.clone()),
                            ..NotarizationTx::default()
                        },
                        Some(&why),
                    )?;
                    eprintln!("\u{2718} not notarized: {why}");
                    1
                }
                Confirmation::NotYet(last_error) => {
                    let why = format!(
                        "transaction {tx_hash} was submitted but the indexer hasn't shown it yet{}",
                        last_error
                            .map(|e| format!(" (last error: {e})"))
                            .unwrap_or_default()
                    );
                    store.update_notarization(
                        pending.id,
                        NotarizationStatus::Submitted,
                        &NotarizationTx {
                            tx_hash: Some(tx_hash),
                            ..NotarizationTx::default()
                        },
                        Some(&why),
                    )?;
                    eprintln!("? {why}; it stays \"submitted\"");
                    3
                }
            }
        }
    };

    let n = store
        .notarization(pending.id)
        .context("the notarization disappeared")?;
    let path = opts.out.as_ref().map_or_else(
        || PathBuf::from(format!("notarization-{}.metis-proof.json", pending.id)),
        PathBuf::from,
    );
    let proof = serde_json::to_vec_pretty(&notary::export_proof(n))?;
    std::fs::write(&path, proof).with_context(|| format!("writing {}", path.display()))?;
    println!("proof written to {}", path.display());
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
}
