//! Option E (`docs/NOTARIZE.md`): notarize by running Midnight's
//! `midnight-node-toolkit` (a Rust CLI) as a child process, instead of the
//! Node sidecar.
//!
//! One notarization is four toolkit runs:
//!
//! 1. `show-address --coin-public`: the wallet's coin public key (the
//!    contract call is built for it).
//! 2. `contract-state`: the notary contract's current state, from the node.
//! 3. `generate-intent circuit … notarize <commitment>`: runs the circuit
//!    through toolkit-js (Node). A commitment that is already recorded fails
//!    here, locally, before anything is proved or paid
//!    ([`Outcome::AlreadyNotarized`]).
//! 4. `send-intent`: syncs the wallet, proves (in-process, or through a proof
//!    server), adds the DUST fee, submits and waits for finalization.
//!
//! The toolkit only reports the transaction hash; the block comes from the
//! indexer afterwards.
//!
//! **Seed:** the toolkit takes wallet seeds only as command-line arguments
//! (`--seed`, `--funding-seed`); it has no environment variable, file or
//! stdin option. Other local users can read a process's arguments, so this
//! is acceptable on a development machine only. Metis never prints the seed
//! and removes it from any toolkit output it shows.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use serde_json::Value;

/// The toolkit-js variant to run: it picks the `@midnight-ntwrk/compact-js`
/// line that matches the compiler. The notary is compiled with 0.36.1, whose
/// output runs on the 0.36.0 variant (both use `compact-runtime` 0.21.0).
pub const DEFAULT_COMPACTC_VERSION: &str = "0.36.0";

/// The notary circuit.
const CIRCUIT: &str = "notarize";

/// The contract's assertion message for a known commitment
/// (`midnight/contract/notary.compact`).
const ALREADY_NOTARIZED: &str = "already notarized";

/// How Metis runs the toolkit.
#[derive(Clone, Debug)]
pub struct Toolkit {
    /// The `midnight-node-toolkit` executable.
    pub bin: PathBuf,
    /// A built toolkit-js (`util/toolkit-js` with `dist/bin.js`); its
    /// `TOOLKIT_JS_PATH`. Needs `node` on `PATH`.
    pub toolkit_js: PathBuf,
    /// `COMPACTC_VERSION` for toolkit-js.
    pub compactc_version: String,
    /// The compiled notary (`midnight/contract/managed/notary`).
    pub contract_dir: PathBuf,
    /// Network id (`undeployed`, `preview`…).
    pub network: String,
    /// Node WebSocket RPC, for syncing and submitting.
    pub node_url: String,
    /// Prove through this proof server; `None` proves in-process.
    pub proof_server: Option<String>,
    /// The toolkit's block and wallet caches, and scratch files. Created
    /// with mode 0700: the wallet cache holds the wallet's coins.
    pub cache_dir: PathBuf,
}

/// A wallet seed: 32 bytes as 64 hex digits. `Debug` doesn't show it.
#[derive(Clone)]
pub struct Seed(String);

impl Seed {
    pub fn parse(hex: &str) -> Result<Self> {
        let hex = hex.trim().trim_start_matches("0x");
        if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            bail!("the seed must be 32 bytes of hex");
        }
        Ok(Self(hex.to_ascii_lowercase()))
    }

    /// Replace the seed in `text`, so toolkit output can be shown.
    fn redact(&self, text: &str) -> String {
        text.replace(&self.0, "[seed]")
    }
}

impl std::fmt::Debug for Seed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Seed(…)")
    }
}

/// How a notarization went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Submitted and finalized. `tx_hash` is lowercase hex without `0x`.
    Submitted { tx_hash: String, timings: Timings },
    /// The contract already holds the commitment: the circuit refused it
    /// locally. Nothing was proved, sent or paid.
    AlreadyNotarized,
}

/// Wall-clock time of each step.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Timings {
    pub coin_public: Duration,
    pub contract_state: Duration,
    pub intent: Duration,
    /// Sync, proving, balancing, submission and finalization.
    pub send: Duration,
}

impl Toolkit {
    /// Notarize `commitment` in the notary contract at `contract` (hex),
    /// paying with `seed`'s wallet.
    pub fn notarize(&self, seed: &Seed, contract: &str, commitment: &[u8; 32]) -> Result<Outcome> {
        let contract = contract.trim_start_matches("0x").to_ascii_lowercase();
        if contract.len() != 64 || !contract.bytes().all(|b| b.is_ascii_hexdigit()) {
            bail!("the contract address must be 32 bytes of hex");
        }
        let work = WorkDir::new(&self.cache_dir)?;
        let config = self.write_contract_config()?;
        let mut timings = Timings::default();

        let t = Instant::now();
        let coin_public = self.coin_public(seed)?;
        timings.coin_public = t.elapsed();

        let t = Instant::now();
        let state = work.path.join("state.mn");
        self.run(
            seed,
            "contract-state",
            args([
                "contract-state".into(),
                "--src-url".into(),
                self.node_url.as_str().into(),
                "--contract-address".into(),
                contract.as_str().into(),
                "--dest-file".into(),
                state.as_os_str().into(),
            ]),
        )?;
        timings.contract_state = t.elapsed();

        // The notary has no private state; toolkit-js wants one anyway.
        let private_state = work.path.join("private-state.json");
        std::fs::write(&private_state, "{}")?;
        let intent = work.path.join("intent.bin");
        let t = Instant::now();
        let generated = self.run_unchecked(
            "generate-intent",
            args([
                "generate-intent".into(),
                "circuit".into(),
                "--config".into(),
                config.as_os_str().into(),
                "--src-url".into(),
                self.node_url.as_str().into(),
                "--network".into(),
                self.network.as_str().into(),
                "--coin-public".into(),
                coin_public.as_str().into(),
                "--contract-address".into(),
                contract.as_str().into(),
                "--input-onchain-state".into(),
                state.as_os_str().into(),
                "--input-private-state".into(),
                private_state.as_os_str().into(),
                "--output-intent".into(),
                intent.as_os_str().into(),
                "--output-private-state".into(),
                work.path.join("private-state-out.json").into(),
                "--output-zswap-state".into(),
                work.path.join("zswap.json").into(),
                CIRCUIT.into(),
                notary_hex(commitment).into(),
            ]),
        )?;
        timings.intent = t.elapsed();
        if !generated.success {
            if is_already_notarized(&generated.text) {
                return Ok(Outcome::AlreadyNotarized);
            }
            bail!(
                "toolkit generate-intent failed ({}):\n{}",
                generated.status,
                tail(&seed.redact(&generated.text), 20)
            );
        }

        let t = Instant::now();
        let mut send = args([
            "--log-json".into(),
            "send-intent".into(),
            "--src-url".into(),
            self.node_url.as_str().into(),
            "--dest-url".into(),
            self.node_url.as_str().into(),
            "--intent-file".into(),
            intent.as_os_str().into(),
            "--compiled-contract-dir".into(),
            self.contract_dir.as_os_str().into(),
            "--funding-seed".into(),
            seed.0.as_str().into(),
        ]);
        if let Some(url) = &self.proof_server {
            send.extend(["--proof-server".into(), url.into()]);
        }
        let sent = self.run(seed, "send-intent", send)?;
        timings.send = t.elapsed();
        let tx_hash = sent_tx_hash(&sent).with_context(|| {
            format!(
                "the toolkit's send-intent output names no finalized transaction:\n{}",
                tail(&seed.redact(&sent), 20)
            )
        })?;
        Ok(Outcome::Submitted { tx_hash, timings })
    }

    /// The wallet's coin public key (hex), which the call is built for.
    fn coin_public(&self, seed: &Seed) -> Result<String> {
        let out = self.run(
            seed,
            "show-address",
            args([
                "show-address".into(),
                "--network".into(),
                self.network.as_str().into(),
                "--seed".into(),
                seed.0.as_str().into(),
                "--coin-public".into(),
            ]),
        )?;
        let key = out
            .lines()
            .map(str::trim)
            .rfind(|l| !l.is_empty())
            .unwrap_or_default();
        if key.len() != 64 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
            bail!("the toolkit's show-address gave no coin public key");
        }
        Ok(key.to_string())
    }

    /// toolkit-js loads the contract through a TypeScript config file, which
    /// it compiles next to itself (`notary.config.js`) and reuses while the
    /// `.ts` is older. Written into the cache with absolute paths, and only
    /// rewritten when it changes.
    fn write_contract_config(&self) -> Result<PathBuf> {
        let dir = std::path::absolute(&self.contract_dir)?;
        if !dir.join("contract").join("index.js").is_file() {
            bail!(
                "{} is not a compiled notary contract (no contract/index.js)",
                dir.display()
            );
        }
        let source = contract_config(&dir);
        let path = self.cache_dir.join("notary.config.ts");
        if std::fs::read_to_string(&path).ok().as_deref() != Some(source.as_str()) {
            std::fs::write(&path, source).with_context(|| format!("writing {}", path.display()))?;
        }
        Ok(path)
    }

    /// Run the toolkit; fail on a non-zero exit. Returns stdout and stderr.
    fn run(&self, seed: &Seed, what: &str, args: Vec<OsString>) -> Result<String> {
        let out = self.run_unchecked(what, args)?;
        if !out.success {
            bail!(
                "toolkit {what} failed ({}):\n{}",
                out.status,
                tail(&seed.redact(&out.text), 20)
            );
        }
        Ok(out.text)
    }

    fn run_unchecked(&self, what: &str, args: Vec<OsString>) -> Result<Ran> {
        create_private_dir(&self.cache_dir)?;
        let cache = std::path::absolute(&self.cache_dir)?;
        let mut fetch_cache = OsString::from("redb:");
        fetch_cache.push(cache.join("fetch.db"));
        log::debug!("running toolkit {what}");
        let out = Command::new(&self.bin)
            .args(args)
            .env("TOOLKIT_JS_PATH", &self.toolkit_js)
            .env("COMPACTC_VERSION", &self.compactc_version)
            .env("MN_FETCH_CACHE", fetch_cache)
            .env("MN_LEDGER_CACHE_DB", cache.join("ledger"))
            // Plain log lines: the toolkit colours them on a terminal.
            .env("NO_COLOR", "1")
            .current_dir(&cache)
            .stdin(Stdio::null())
            .output()
            .with_context(|| format!("starting {}", self.bin.display()))?;
        let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&out.stderr));
        Ok(Ran {
            success: out.status.success(),
            status: out.status.to_string(),
            text,
        })
    }
}

struct Ran {
    success: bool,
    status: String,
    text: String,
}

fn args<const N: usize>(list: [OsString; N]) -> Vec<OsString> {
    list.into()
}

fn notary_hex(bytes: &[u8; 32]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The toolkit-js config for the compiled contract in `dir` (absolute).
fn contract_config(dir: &Path) -> String {
    // JSON strings are valid TypeScript string literals.
    let module = serde_json::to_string(&dir.join("contract").join("index.js")).unwrap_or_default();
    let assets = serde_json::to_string(dir).unwrap_or_default();
    format!(
        "// Written by Metis (docs/NOTARIZE.md, option E). The notary has no witnesses\n\
         // and no private state.\n\
         import {{ CompiledContract, ContractExecutable }} from '@midnight-ntwrk/compact-js/effect';\n\
         import {{ Contract }} from {module};\n\
         \n\
         export default {{\n  \
           contractExecutable: CompiledContract.make('metis-notary', Contract).pipe(\n    \
             CompiledContract.withVacantWitnesses,\n    \
             CompiledContract.withCompiledFileAssets({assets}),\n    \
             ContractExecutable.make,\n  \
           ),\n  \
           createInitialPrivateState: () => ({{}}),\n\
         }};\n"
    )
}

/// The circuit's assertion, as toolkit-js reports it.
fn is_already_notarized(output: &str) -> bool {
    output.contains(&format!("failed assert: {ALREADY_NOTARIZED}"))
}

/// The hash of the transaction `send-intent --log-json` submitted, once it
/// reported finalization. Lowercase hex, no `0x`.
fn sent_tx_hash(output: &str) -> Option<String> {
    let mut hash = None;
    let mut finalized = false;
    for line in output.lines() {
        let Ok(entry) = serde_json::from_str::<Value>(line.trim()) else {
            continue;
        };
        let fields = entry.get("fields");
        match fields
            .and_then(|f| f.get("message"))
            .and_then(Value::as_str)
        {
            Some("SENDING") => {
                hash = fields
                    .and_then(|f| f.get("midnight_tx_hash"))
                    .and_then(Value::as_str)
                    .map(|h| h.trim_start_matches("0x").to_ascii_lowercase());
                finalized = false;
            }
            Some("FINALIZED") => finalized = true,
            _ => {}
        }
    }
    hash.filter(|h| finalized && h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// The last `n` lines of `text`.
fn tail(text: &str, n: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

fn create_private_dir(dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
            .with_context(|| format!("restricting {}", dir.display()))?;
    }
    Ok(())
}

/// Scratch files for one notarization, removed afterwards.
struct WorkDir {
    path: PathBuf,
}

impl WorkDir {
    fn new(cache_dir: &Path) -> Result<Self> {
        create_private_dir(cache_dir)?;
        let mut tag = [0u8; 8];
        getrandom::fill(&mut tag).map_err(|e| anyhow::anyhow!("random: {e}"))?;
        let name: String = tag.iter().map(|b| format!("{b:02x}")).collect();
        let path = std::path::absolute(cache_dir.join(format!("work-{name}")))?;
        create_private_dir(&path)?;
        Ok(Self { path })
    }
}

impl Drop for WorkDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEED: &str = "5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a";

    #[test]
    fn seeds() {
        let seed = Seed::parse(&format!("0x{}", SEED.to_uppercase())).unwrap();
        assert_eq!(format!("{seed:?}"), "Seed(…)");
        assert_eq!(
            seed.redact(&format!("bad seed {SEED}!")),
            "bad seed [seed]!"
        );
        assert!(Seed::parse("abcd").is_err());
        assert!(Seed::parse(&"zz".repeat(32)).is_err());
    }

    /// Lines as toolkit 2.1.101 writes them with `--log-json` (trimmed).
    #[test]
    fn finds_the_finalized_transaction() {
        let log = r#"{"timestamp":"2026-11-19T17:35:38Z","level":"INFO","fields":{"message":"Proof server URL: http://127.0.0.1:16300"}}
    Proving request: 226646 bytes
{"timestamp":"2026-11-19T17:35:45Z","level":"INFO","fields":{"message":"SENDING","url":"ws://127.0.0.1:19944","midnight_tx_hash":"0xAE2F0E9C7C165D19E07EF4FC3DA863F0A450000AFBE2CB196630F3D2A60EFFED"},"target":"midnight_node_toolkit::sender"}
{"timestamp":"2026-11-19T17:35:45Z","level":"INFO","fields":{"message":"SENT"}}
{"timestamp":"2026-11-19T17:35:48Z","level":"INFO","fields":{"message":"BEST_BLOCK"}}
{"timestamp":"2026-11-19T17:36:01Z","level":"INFO","fields":{"message":"FINALIZED"}}"#;
        assert_eq!(
            sent_tx_hash(log).as_deref(),
            Some("ae2f0e9c7c165d19e07ef4fc3da863f0a450000afbe2cb196630f3d2a60effed")
        );
        // Sent but never finalized.
        let unfinished: String = log.lines().take(4).collect::<Vec<_>>().join("\n");
        assert_eq!(sent_tx_hash(&unfinished), None);
        assert_eq!(sent_tx_hash("no json here"), None);
    }

    #[test]
    fn recognises_a_known_commitment() {
        let out = "toolkit-js> Failed to invoke circuit\ntoolkit-js> .. Error executing circuit 'notarize'\n\
                   toolkit-js>    failed assert: already notarized\n";
        assert!(is_already_notarized(out));
        assert!(!is_already_notarized("failed assert: something else"));
    }

    #[test]
    fn writes_a_contract_config_with_absolute_paths() {
        let config = contract_config(Path::new("/opt/metis/notary"));
        assert!(
            config.contains(r#"import { Contract } from "/opt/metis/notary/contract/index.js";"#)
        );
        assert!(config.contains(r#"withCompiledFileAssets("/opt/metis/notary")"#));
    }

    /// A stand-in toolkit in shell: checks the environment and arguments
    /// Metis passes, and answers like the real one.
    #[cfg(unix)]
    #[test]
    fn runs_the_four_steps() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = std::env::temp_dir().join(format!("metis-toolkit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let contract_dir = dir.join("notary");
        std::fs::create_dir_all(contract_dir.join("contract")).unwrap();
        std::fs::write(contract_dir.join("contract/index.js"), "").unwrap();
        let fake = dir.join("toolkit.sh");
        std::fs::write(
            &fake,
            r#"#!/bin/sh
[ "$COMPACTC_VERSION" = 0.36.0 ] || { echo "bad COMPACTC_VERSION"; exit 9; }
case "$MN_FETCH_CACHE" in redb:*/fetch.db) ;; *) echo "bad cache"; exit 9 ;; esac
case "$1" in
  show-address) echo "b17729036f4a86614e73e59a267a53a3e1538c31fa69a0d2e977c670dee24ea5" ;;
  contract-state) while [ "$1" != --dest-file ]; do shift; done; echo state > "$2" ;;
  generate-intent)
    for a in "$@"; do last="$a"; done
    if [ "$last" = "$(printf '%064d' 0)" ]; then
      echo "toolkit-js>    failed assert: already notarized"; exit 1
    fi ;;
  --log-json)
    echo '{"fields":{"message":"SENDING","midnight_tx_hash":"0x'"$(printf '%064d' 7)"'"}}'
    echo '{"fields":{"message":"FINALIZED"}}' ;;
  *) echo "unexpected $1"; exit 9 ;;
esac
"#,
        )
        .unwrap();
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        let toolkit = Toolkit {
            bin: fake,
            toolkit_js: dir.join("toolkit-js"),
            compactc_version: DEFAULT_COMPACTC_VERSION.into(),
            contract_dir,
            network: "undeployed".into(),
            node_url: "ws://127.0.0.1:1".into(),
            proof_server: None,
            cache_dir: dir.join("cache"),
        };
        let seed = Seed::parse(SEED).unwrap();
        let contract = "ab".repeat(32);
        let mut commitment = [0u8; 32];
        commitment[31] = 1;
        match toolkit.notarize(&seed, &contract, &commitment).unwrap() {
            Outcome::Submitted { tx_hash, .. } => assert_eq!(tx_hash, format!("{:064}", 7)),
            other => panic!("{other:?}"),
        }
        assert_eq!(
            toolkit.notarize(&seed, &contract, &[0; 32]).unwrap(),
            Outcome::AlreadyNotarized
        );
        let mode = std::fs::metadata(dir.join("cache"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o700);
        // Scratch directories are gone; the config stays for reuse.
        let left: Vec<_> = std::fs::read_dir(dir.join("cache"))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(left, ["notary.config.ts"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
