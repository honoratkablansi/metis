//! `metis stake …`: habit stakes from the command line, on a local devnet
//! (`--native --dev-config`, like `metis notarize --native`). The same code
//! paths as the app will use ([`crate::native::stake`]).

use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context as _, Result, anyhow, bail};
use serde_json::{Value, json};

use super::contract::{Bytes32, MAX_WEEKS, Outcome, StakeLedger, Variant, referee_id};
use super::program::Action;
use crate::native::stake::{self as chain, ForfeitTo, StakeLanded, StakeRequest};
use crate::notary::to_hex;
use crate::store::Store;

pub const HELP: &str = "  metis stake --new-referee                   make a referee secret (keep it private) and its id
  metis stake --native --dev-config <file> --deploy
                                              deploy a stake contract (final: no maintenance authority)
  metis stake --native --dev-config <file> --create --habit-name <name> --per-week <tNIGHT>
              --weeks <n> --referee-id <hex> (--forfeit-to <address> | --lock)
              [--grace <secs>] [--start <unix secs>]
                                              stake per-week × weeks tNIGHT from the wallet on a habit
                                              (the habit's name stays on this computer)
  metis stake --native --dev-config <file> --settle <stake id> --week <k> (--met | --missed)
              [--referee-secret <hex>]        settle a week as its referee (secret: flag, else
                                              refereeSecret in the dev config)
  metis stake --native --dev-config <file> --expire <stake id> --week <k>
                                              pay out a week nobody settled in time (to the staker)
  metis stake --native --dev-config <file> --show [<stake id>]
                                              the contract's NIGHT, its stakes and their weeks
        --contract <hex>     the stake contract (default: stakeContractAddress in the dev config)
        --dev-week           the devnet build of the contract (180 s weeks, 240 s minimum grace),
                             for end-to-end runs; refused on any network but the local devnet
        --on-public-network  allow a dev config for preview or preprod (test wallets only)
";

const USAGE: &str = "usage: metis stake --new-referee
       metis stake --native --dev-config <file> --deploy [--dev-week]
       metis stake --native --dev-config <file> --create --habit-name <name> --per-week <tNIGHT> --weeks <n> --referee-id <hex> (--forfeit-to <address> | --lock) [--grace <secs>] [--start <unix secs>] [--contract <hex>] [--dev-week]
       metis stake --native --dev-config <file> --settle <stake id> --week <k> (--met | --missed) [--referee-secret <hex>] [--contract <hex>] [--dev-week]
       metis stake --native --dev-config <file> --expire <stake id> --week <k> [--contract <hex>] [--dev-week]
       metis stake --native --dev-config <file> --show [<stake id>] [--contract <hex>] [--dev-week]";

/// A usage error (exit status 2) rather than a failure (1).
#[derive(Debug)]
struct Usage(String);

impl std::fmt::Display for Usage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Usage {}

fn usage(why: &str) -> anyhow::Error {
    anyhow!(Usage(format!("{why}\n{USAGE}")))
}

pub fn run(args: &[String]) -> i32 {
    match dispatch(args) {
        Ok(()) => 0,
        Err(e) if e.downcast_ref::<Usage>().is_some() => {
            eprintln!("metis stake: {e}");
            2
        }
        Err(e) => {
            eprintln!("metis stake: {e:#}");
            1
        }
    }
}

fn has(args: &[String], flag: &str) -> bool {
    args.iter().any(|a| a == flag)
}

/// The value after `flag`; a usage error if it's missing.
fn value<'a>(args: &'a [String], flag: &str) -> Result<Option<&'a str>> {
    match crate::cli::flag_value(args, flag) {
        None => Ok(None),
        Some(Some(v)) if !v.starts_with("--") => Ok(Some(v)),
        Some(_) => Err(usage(&format!("{flag} needs a value"))),
    }
}

fn need<'a>(args: &'a [String], flag: &str) -> Result<&'a str> {
    value(args, flag)?.ok_or_else(|| usage(&format!("{flag} is required")))
}

fn hex32(text: &str, what: &str) -> Result<Bytes32> {
    crate::notary::from_hex32(text.trim().trim_start_matches("0x"))
        .with_context(|| format!("{what} is not 32 bytes of hex"))
}

fn number<T: std::str::FromStr>(text: &str, what: &str) -> Result<T> {
    text.parse()
        .map_err(|_| usage(&format!("{what}: {text:?} is not a number in range")))
}

fn dispatch(args: &[String]) -> Result<()> {
    if has(args, "--new-referee") {
        let mut secret = [0u8; 32];
        getrandom::fill(&mut secret).map_err(|e| anyhow!("no randomness: {e}"))?;
        println!(
            "referee secret {}  (give it to the referee only)",
            to_hex(&secret)
        );
        println!(
            "referee id     {}  (goes on-chain with each stake)",
            to_hex(&referee_id(&secret))
        );
        return Ok(());
    }
    if !has(args, "--native") {
        return Err(usage(
            "stakes need --native --dev-config <file> (local devnet)",
        ));
    }
    let config_path = need(args, "--dev-config")?;
    let public = has(args, "--on-public-network");
    let raw = crate::cli::read_dev_config_on(Path::new(config_path), "metis stake", public)?;
    let mut config = crate::native::Config::from_json(&raw)?;
    config.state_dir = Some(crate::native::state_dir(
        &Store::data_dir(),
        &config.endpoints.network_id,
    ));
    let variant = if has(args, "--dev-week") {
        Variant::DevnetShortWeek
    } else {
        Variant::Production
    };
    variant.check_network(&config.endpoints.network_id)?;

    if has(args, "--deploy") {
        return deploy(&config, variant);
    }
    let contract = match value(args, "--contract")? {
        Some(c) => c.to_string(),
        None => raw
            .get("stakeContractAddress")
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| {
                usage("--contract <hex> (or stakeContractAddress in the dev config) is required")
            })?,
    };
    let contract = to_hex(&hex32(&contract, "the stake contract address")?);

    if has(args, "--show") {
        let id = match crate::cli::flag_value(args, "--show") {
            Some(Some(v)) if !v.starts_with("--") => Some(hex32(v, "the stake id")?),
            _ => None,
        };
        return show(&config, variant, &contract, id);
    }
    if has(args, "--create") {
        return create(args, &config, variant, &contract);
    }
    if let Some(id) = value(args, "--settle")? {
        let id = hex32(id, "the stake id")?;
        let k: u8 = number(need(args, "--week")?, "--week")?;
        let met = match (has(args, "--met"), has(args, "--missed")) {
            (true, false) => true,
            (false, true) => false,
            _ => return Err(usage("--settle takes one of --met or --missed")),
        };
        let secret = match value(args, "--referee-secret")? {
            Some(s) => s.to_string(),
            None => raw
                .get("refereeSecret")
                .and_then(Value::as_str)
                .map(str::to_string)
                .ok_or_else(|| {
                    usage("--referee-secret <hex> (or refereeSecret in the dev config) is required")
                })?,
        };
        let referee_secret = hex32(&secret, "the referee secret")?;
        let action = Action::Settle {
            id,
            k,
            met,
            referee_secret,
        };
        return call(&config, variant, &contract, action);
    }
    if let Some(id) = value(args, "--expire")? {
        let id = hex32(id, "the stake id")?;
        let k: u8 = number(need(args, "--week")?, "--week")?;
        return call(&config, variant, &contract, Action::Expire { id, k });
    }
    Err(usage("nothing to do"))
}

fn say(line: &str) {
    println!("{line}");
}

fn print_landed(what: &str, l: &crate::native::Landed, started: Instant) {
    let t = &l.timings;
    println!(
        "\u{2714} {what} in block {}, transaction {} ({:.1} s from start)",
        l.block_height,
        l.tx_hash,
        started.elapsed().as_secs_f64()
    );
    println!(
        "timings ms: build {}, prove {}, submit {}, inclusion {}; fee {} SPECK (indexer: {})",
        t.build_ms,
        t.prove_ms,
        t.submit_ms,
        t.inclusion_ms,
        l.fee,
        l.fee_reported.as_deref().unwrap_or("?")
    );
}

fn deploy(config: &crate::native::Config, v: Variant) -> Result<()> {
    let started = Instant::now();
    let d = chain::deploy(config, v, say)?;
    print_landed(
        &format!("deployed stake contract {} ({})", d.address, v.name()),
        &d.landed,
        started,
    );
    println!("stake contract {}", d.address);
    Ok(())
}

fn create(
    args: &[String],
    config: &crate::native::Config,
    v: Variant,
    contract: &str,
) -> Result<()> {
    let habit = need(args, "--habit-name")?;
    let per_week = crate::cli::parse_night(need(args, "--per-week")?)?;
    let per_week = u64::try_from(per_week).map_err(|_| anyhow!("--per-week is too large"))?;
    let weeks: u8 = number(need(args, "--weeks")?, "--weeks")?;
    if weeks == 0 || weeks > MAX_WEEKS {
        return Err(usage(&format!("--weeks must be 1..{MAX_WEEKS}")));
    }
    let referee = hex32(need(args, "--referee-id")?, "--referee-id")?;
    let forfeit = match (value(args, "--forfeit-to")?, has(args, "--lock")) {
        (Some(a), false) => ForfeitTo::Address(a.to_string()),
        (None, true) => ForfeitTo::Lock,
        _ => {
            return Err(usage(
                "--create takes one of --forfeit-to <address> or --lock",
            ));
        }
    };
    let grace = value(args, "--grace")?
        .map(|g| number(g, "--grace"))
        .transpose()?;
    let start = value(args, "--start")?
        .map(|s| number(s, "--start"))
        .transpose()?;
    let req = StakeRequest {
        per_week,
        weeks,
        referee,
        forfeit,
        grace,
        start,
    };
    let started = Instant::now();
    let (id, l) = chain::create(config, v, contract, &req, say)?;
    print_call("staked", &l, started);
    println!("stake id {}", to_hex(&id));
    remember(config, v, contract, &id, habit, &l.landed.tx_hash)?;
    println!("(the habit's name {habit:?} is kept on this computer only)");
    Ok(())
}

fn call(config: &crate::native::Config, v: Variant, contract: &str, action: Action) -> Result<()> {
    let what = match action {
        Action::Settle { k, met, .. } => {
            format!("settled week {k} as {}", if met { "met" } else { "missed" })
        }
        Action::Expire { k, .. } => format!("expired week {k}"),
        Action::Stake(_) => bail!("internal: stake through create"),
    };
    let started = Instant::now();
    let l = chain::call(config, v, contract, action, say)?;
    print_call(&what, &l, started);
    Ok(())
}

fn print_call(what: &str, l: &StakeLanded, started: Instant) {
    print_landed(
        &format!("{what} ({})", l.action.circuit().name()),
        &l.landed,
        started,
    );
    if l.night.into > 0 {
        println!(
            "NIGHT: {} STAR into the contract; spent {} STAR of wallet outputs, {} STAR change back",
            l.night.into, l.spent, l.change
        );
    }
    for (to, v) in &l.night.payouts {
        println!("NIGHT: the contract paid {v} STAR to {}", to_hex(to));
    }
    if l.night.into == 0 && l.night.payouts.is_empty() {
        println!("NIGHT: none moved (a missed week in lock mode stays in the contract)");
    }
    if let Some(g) = l.guaranteed_offer {
        println!(
            "unshielded offer in the {} section",
            if g { "guaranteed" } else { "fallible" }
        );
    }
}

/// Where this computer remembers the habit behind each stake it made.
fn records_file(config: &crate::native::Config) -> PathBuf {
    crate::native::state_dir(&Store::data_dir(), &config.endpoints.network_id).join("stakes.json")
}

fn records(config: &crate::native::Config) -> Value {
    std::fs::read(records_file(config))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_else(|| json!({}))
}

fn remember(
    config: &crate::native::Config,
    v: Variant,
    contract: &str,
    id: &Bytes32,
    habit: &str,
    tx: &str,
) -> Result<()> {
    let path = records_file(config);
    let mut all = records(config);
    if let Some(map) = all.as_object_mut() {
        map.insert(
            to_hex(id),
            json!({ "habit": habit, "contract": contract, "build": v.name(), "tx": tx }),
        );
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    std::fs::write(&path, serde_json::to_vec_pretty(&all)?)
        .with_context(|| format!("writing {}", path.display()))
}

fn when(secs: u64) -> String {
    chrono::DateTime::from_timestamp(i64::try_from(secs).unwrap_or(i64::MAX), 0).map_or_else(
        || secs.to_string(),
        |t| t.format("%Y-%m-%d %H:%M:%S UTC").to_string(),
    )
}

fn show(
    config: &crate::native::Config,
    v: Variant,
    contract: &str,
    only: Option<Bytes32>,
) -> Result<()> {
    let view = chain::view(&config.endpoints, v, contract)?;
    let notes = records(config);
    println!(
        "stake contract {} ({}): maintenance authority final, verifier keys match",
        view.address,
        view.variant.name()
    );
    println!("NIGHT held by the contract: {} STAR", view.night_balance);
    let ledger: &StakeLedger = &view.ledger;
    let mut shown = 0;
    for (id, s) in &ledger.stakes {
        if only.is_some_and(|o| o != *id) {
            continue;
        }
        shown += 1;
        let hex = to_hex(id);
        let habit = notes
            .get(&hex)
            .and_then(|n| n.get("habit"))
            .and_then(Value::as_str);
        println!();
        println!(
            "stake {hex}{}",
            habit.map(|h| format!(" ({h})")).unwrap_or_default()
        );
        println!("  staker      {}", to_hex(&s.staker));
        println!("  referee id  {}", to_hex(&s.referee));
        match s.payee(false) {
            Some(to) => println!("  forfeit     to {}", to_hex(&to)),
            None => println!("  forfeit     lock (missed weeks stay in the contract)"),
        }
        println!(
            "  amount      {} STAR × {} weeks = {} STAR; grace {} s",
            s.per_week,
            s.weeks,
            s.total(),
            s.grace
        );
        if let Some((unpaid, locked)) = ledger.held(id) {
            println!("  held        {unpaid} STAR for unpaid weeks, {locked} STAR locked for good");
        }
        for k in 0..s.weeks {
            let state = ledger.outcome(id, k).map_or("open", Outcome::name);
            println!(
                "  week {k:>2}     ends {}, settle until {}: {state}",
                s.week_end(v, k).map(when).unwrap_or_default(),
                s.grace_end(v, k).map(when).unwrap_or_default(),
            );
        }
    }
    if shown == 0 {
        if let Some(o) = only {
            bail!("no stake {} in this contract", to_hex(&o));
        }
        println!("no stakes yet");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn usage_errors_are_exit_2() {
        assert_eq!(run(&strings(&[])), 2);
        assert_eq!(run(&strings(&["--deploy"])), 2);
        assert_eq!(run(&strings(&["--native"])), 2);
        assert_eq!(run(&strings(&["--native", "--dev-config"])), 2);
    }

    #[test]
    fn public_networks_and_the_short_week_build_are_refused() {
        let dir = std::env::temp_dir().join(format!("metis-stake-cli-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");
        let cfg = |network: &str| {
            json!({
                "networkId": network,
                "nodeUrl": "ws://127.0.0.1:1",
                "indexerUrl": "http://127.0.0.1:1/api/v4/graphql",
                "seed": "00".repeat(32),
            })
            .to_string()
        };
        std::fs::write(&path, cfg("preview")).unwrap();
        let p = path.to_str().unwrap();
        // Refused before any network access: a failure, not a usage error.
        assert_eq!(
            run(&strings(&["--native", "--dev-config", p, "--deploy"])),
            1
        );
        assert_eq!(
            run(&strings(&[
                "--native",
                "--dev-config",
                p,
                "--deploy",
                "--dev-week",
                "--on-public-network"
            ])),
            1
        );
        std::fs::write(&path, cfg("undeployed")).unwrap();
        assert_eq!(
            run(&strings(&["--native", "--dev-config", p, "--show"])),
            2,
            "no contract"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn new_referee_works_offline() {
        assert_eq!(run(&strings(&["--new-referee"])), 0);
    }
}
