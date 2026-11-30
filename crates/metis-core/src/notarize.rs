//! Notarize from the app (phases N3 and B1, `docs/NOTARIZE.md` §4, §7, §9).
//!
//! - [`NotaryConfig`]: the network, endpoints, contract and backend, from
//!   the Notarize settings.
//! - [`Notary`]: the backend boundary. The UI and `metis notarize` call it
//!   the same way whichever backend runs:
//!   - native (default, `src/notarize_native.rs` over `src/native`): keys,
//!     DUST, proving and submission in-process;
//!   - sidecar (developer option, [`SidecarNotary`]): the Node sidecar's
//!     life. Started on demand (first call), its wallet seed taken from the
//!     OS keyring and passed over stdin, restarted with exponential backoff
//!     after a crash, stopped on request.
//!
//!   Every call blocks: callers run it off the UI thread. Progress and the
//!   transaction hash come as [`Event`]s while a notarization runs.
//! - [`NotaryError`]: stable codes with sentences a user can act on.
//! - The notarization records: what a `submitted` notification, an answer or
//!   a lookup means for a stored row, and which rows to resume after a
//!   restart. The UI and `metis notarize` share all of it.
//!
//! Nothing here runs unless Notarize is enabled.

#[cfg(test)]
use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::indexer;
use crate::notary::{self, Target};
use crate::seed::{self, SeedError, SeedStore};
use crate::settings::{MidnightNetwork, NotarizeSettings, NotaryBackend, non_empty};
use crate::sidecar::{Notification, RpcError, Sidecar, Stderr, TransportError};
use crate::store::{Id, NotarizationStatus, NotarizationTx, Store};

/// Overrides the `node` binary (after the setting).
pub const NODE_VAR: &str = "METIS_NODE";
/// Overrides the sidecar's `main.js` (after the setting).
pub const SIDECAR_VAR: &str = "METIS_SIDECAR";
/// Chooses the backend (`native` or `sidecar`), over the setting.
pub const BACKEND_VAR: &str = "METIS_NOTARIZE_BACKEND";
/// Node major version the sidecar needs.
const NODE_MAJOR: u32 = 22;

/// The proof server image the sidecar's protocol version is tested with.
pub const PROOF_SERVER_IMAGE: &str = "midnightntwrk/proof-server:9.0.2";

/// How long each method may take. `notarize` and `registerDust` wait for
/// sync (2 min), proving and a block; a first proof may also wait for the
/// proof server to download parameters.
fn timeout_for(method: &str) -> Duration {
    match method {
        "init" => Duration::from_secs(300),
        "notarize" | "registerDust" | "deploy" => Duration::from_secs(20 * 60),
        _ => Duration::from_secs(60),
    }
}

// ----- errors --------------------------------------------------------------

/// Why Notarize couldn't do something. `Display` is a sentence for the user.
#[cfg_attr(not(feature = "native"), allow(dead_code))] // made by the native backend
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotaryError {
    /// Notarize is turned off.
    Disabled,
    NodeMissing {
        node: String,
        why: String,
    },
    NodeTooOld {
        node: String,
        version: String,
    },
    SidecarMissing {
        tried: Vec<PathBuf>,
    },
    Seed(SeedError),
    /// A setting is unusable (bad URL, no contract…).
    Config(String),
    /// The sidecar stopped; its last stderr lines.
    Crashed(String),
    Timeout {
        method: String,
        after: Duration,
    },
    /// The sidecar's own error answer.
    Rpc(RpcError),
    /// Waiting before the next start attempt.
    Backoff {
        retry_in: Duration,
        last: Box<NotaryError>,
    },
    /// The sidecar answered something Metis doesn't understand.
    Unexpected(String),
    /// The native backend failed.
    Native(NativeError),
}

/// Why the native backend failed, as far as the user can act on it.
#[cfg_attr(not(feature = "native"), allow(dead_code))] // made by the native backend
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NativeError {
    NoDust {
        need: u128,
        balance: u128,
    },
    NoContract(String),
    /// Not a Metis notary, or a notary built from another `notary.compact`.
    WrongContract(String),
    Network(String),
    /// The ZK parameters can't be downloaded (or are damaged).
    Params(String),
    Rejected(String),
    TxFailed(String),
    /// No NIGHT to register for DUST.
    NoNight,
    /// A first registration waits for its NIGHT to generate its fee.
    DustNotYet {
        need: u128,
        available: u128,
        wait_secs: u64,
    },
    /// The NIGHT can never generate its own registration fee.
    NightTooSmall {
        need: u128,
        cap: u128,
    },
    /// The node's runtime isn't the one this Metis submits for.
    NodeChanged(String),
    Other(String),
}

impl NotaryError {
    /// A stable name, for logs and tests.
    pub fn code(&self) -> &str {
        match self {
            NotaryError::Disabled => "DISABLED",
            NotaryError::NodeMissing { .. } => "NODE_MISSING",
            NotaryError::NodeTooOld { .. } => "NODE_TOO_OLD",
            NotaryError::SidecarMissing { .. } => "SIDECAR_MISSING",
            NotaryError::Seed(SeedError::Unavailable(_)) => "NO_KEYRING",
            NotaryError::Seed(_) => "SEED",
            NotaryError::Config(_) => "CONFIG",
            NotaryError::Crashed(_) => "CRASHED",
            NotaryError::Timeout { .. } => "TIMEOUT",
            NotaryError::Rpc(e) => &e.name,
            NotaryError::Backoff { last, .. } => last.code(),
            NotaryError::Unexpected(_) => "UNEXPECTED",
            NotaryError::Native(e) => match e {
                NativeError::NoDust { .. } => "NO_DUST",
                NativeError::NoContract(_) => "NO_CONTRACT",
                NativeError::WrongContract(_) => "WRONG_CONTRACT",
                NativeError::Network(_) => "NETWORK",
                NativeError::Params(_) => "PARAMS",
                NativeError::Rejected(_) => "TX_REJECTED",
                NativeError::TxFailed(_) => "TX_FAILED",
                NativeError::NoNight => "NO_FUNDS",
                NativeError::DustNotYet { .. } => "DUST_NOT_YET",
                NativeError::NightTooSmall { .. } => "NIGHT_TOO_SMALL",
                NativeError::NodeChanged(_) => "NODE_CHANGED",
                NativeError::Other(_) => "NATIVE",
            },
        }
    }

    /// Errors that a retry won't fix: the user has to change something
    /// first. No automatic restart after these.
    pub fn is_permanent(&self) -> bool {
        match self {
            NotaryError::Disabled
            | NotaryError::NodeMissing { .. }
            | NotaryError::NodeTooOld { .. }
            | NotaryError::SidecarMissing { .. }
            | NotaryError::Seed(_)
            | NotaryError::Config(_) => true,
            NotaryError::Rpc(e) => matches!(
                e.name.as_str(),
                "INVALID_PARAMS" | "NOT_ALLOWED" | "METHOD_NOT_FOUND"
            ),
            NotaryError::Backoff { .. }
            | NotaryError::Crashed(_)
            | NotaryError::Timeout { .. }
            | NotaryError::Unexpected(_)
            | NotaryError::Native(_) => false,
        }
    }
}

impl fmt::Display for NotaryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NotaryError::Disabled => {
                f.write_str("Notarize is turned off (Preferences → Accounts → Midnight).")
            }
            NotaryError::NodeMissing { node, why } => write!(
                f,
                "Notarize needs Node.js {NODE_MAJOR} or newer, but `{node}` couldn't be run ({why}). \
                 Install Node.js, or set its path in settings.json (notarize.node_path) or {NODE_VAR}."
            ),
            NotaryError::NodeTooOld { node, version } => write!(
                f,
                "Notarize needs Node.js {NODE_MAJOR} or newer; `{node}` is {version}."
            ),
            NotaryError::SidecarMissing { tried } => {
                let tried: Vec<String> = tried.iter().map(|p| p.display().to_string()).collect();
                write!(
                    f,
                    "The Notarize sidecar wasn't found (looked for {}). Reinstall Metis, or set \
                     notarize.sidecar_path in settings.json or {SIDECAR_VAR}.",
                    tried.join(", ")
                )
            }
            NotaryError::Seed(e) => write!(f, "{e}."),
            NotaryError::Config(why) => f.write_str(why),
            NotaryError::Crashed(stderr) => {
                let last = stderr.lines().rev().find(|l| !l.trim().is_empty());
                match last {
                    Some(line) => write!(f, "The Notarize sidecar stopped unexpectedly: {line}"),
                    None => f.write_str("The Notarize sidecar stopped unexpectedly."),
                }
            }
            NotaryError::Timeout { method, after }
                if method == "notarize" || method == "registerDust" =>
            {
                write!(
                    f,
                    "No answer after {} minutes. If this is the first transaction, the proof server may be \
                 stuck downloading its parameters (rootless Docker often has no outbound network): see \
                 \"Notarize\" in the README to fill its cache by hand.",
                    after.as_secs() / 60
                )
            }
            NotaryError::Timeout { method, after } => {
                write!(
                    f,
                    "The Notarize sidecar didn't answer {method} within {} s.",
                    after.as_secs()
                )
            }
            NotaryError::Rpc(e) => f.write_str(&rpc_message(e)),
            NotaryError::Backoff { retry_in, last } => {
                write!(f, "{last} (retrying in {} s)", retry_in.as_secs().max(1))
            }
            NotaryError::Unexpected(why) => {
                write!(f, "The Notarize sidecar gave an unexpected answer: {why}")
            }
            NotaryError::Native(e) => f.write_str(&native_message(e)),
        }
    }
}

impl std::error::Error for NotaryError {}

/// The sidecar's error codes (`midnight/sidecar/src/errors.ts`) as advice.
fn rpc_message(e: &RpcError) -> String {
    match e.name.as_str() {
        "NOT_SYNCED" => "The wallet is still catching up with the network. Try again in a minute.".into(),
        "NO_FUNDS" => "The wallet has no tNIGHT yet. Use Get test funds (Preferences → Accounts → Midnight), \
                       then Register for DUST."
            .into(),
        "NO_DUST" => "The wallet has no DUST to pay the fee yet. Register for DUST (Preferences → Accounts → \
                      Midnight) and wait a few minutes while it accrues."
            .into(),
        "PROOF_SERVER_DOWN" => format!(
            "The proof server isn't answering. It runs locally in Docker: \
             `docker run -d -p 127.0.0.1:6300:6300 {PROOF_SERVER_IMAGE} midnight-proof-server -v`. \
             If it runs but proving fails, it may be unable to download its parameters (often with \
             rootless Docker): see \"Notarize\" in the README. ({})",
            e.message
        ),
        "NETWORK" => format!("Can't reach the Midnight network: {}", e.message),
        "NO_CONTRACT" => format!(
            "No notary contract for this network: {}. Set its address under Advanced in Preferences → \
             Accounts → Midnight.",
            e.message
        ),
        "TX_FAILED" => format!("The transaction failed: {}", e.message),
        "INVALID_PARAMS" => format!("A Notarize setting is invalid: {}", e.message),
        "SHUTTING_DOWN" => "The Notarize sidecar is shutting down. Try again.".into(),
        _ => format!("The Notarize sidecar failed: {}", e.message),
    }
}

/// Native failures as advice, worded like the sidecar's codes.
fn native_message(e: &NativeError) -> String {
    match e {
        NativeError::NoDust { need, balance } => format!(
            "The wallet doesn't have enough DUST to pay the fee (it has {} DUST, the fee needs about {}). \
             DUST is generated by NIGHT registered for it. Get tNIGHT if the wallet has none, use Register \
             for DUST (Preferences → Accounts → Midnight), then wait a few minutes.",
            format_amount(*balance, 15),
            format_amount(*need, 15)
        ),
        NativeError::NoContract(why) => format!(
            "No notary contract for this network: {why}. Set its address under Advanced in Preferences → \
             Accounts → Midnight."
        ),
        NativeError::WrongContract(why) => format!(
            "The contract at this address isn't the notary this version of Metis was built for: {why}. \
             Check the address under Advanced in Preferences → Accounts → Midnight."
        ),
        NativeError::Network(why) => format!("Can't reach the Midnight network: {why}"),
        NativeError::Params(why) => format!(
            "The zero-knowledge parameters couldn't be downloaded or read ({why}). Metis fetches them once \
             from https://srs.midnight.network/ into {} (about 33 MB). Check the internet connection and \
             try again, or fill that folder by hand (see \"Notarize\" in the README).",
            params_dir()
        ),
        NativeError::Rejected(why) => format!("The network refused the transaction: {why}"),
        NativeError::TxFailed(why) => format!("The transaction failed: {why}"),
        NativeError::NoNight => {
            "This wallet has no tNIGHT to register for DUST. Use Get Test Funds \
                                 (Preferences → Accounts → Midnight) first."
                .into()
        }
        NativeError::DustNotYet {
            need,
            available,
            wait_secs,
        } => format!(
            "Not yet: a first registration pays its fee from the DUST the NIGHT has generated so far, \
             and that's {} DUST against a fee of about {}. Try again in about {}.",
            format_amount(*available, 15),
            format_amount(*need, 15),
            minutes(*wait_secs)
        ),
        NativeError::NightTooSmall { need, cap } => format!(
            "This wallet's NIGHT is too little to pay its own registration fee: it can generate at most {} \
             DUST, and the fee is about {}. Send more tNIGHT to this wallet, then try again.",
            format_amount(*cap, 15),
            format_amount(*need, 15)
        ),
        NativeError::NodeChanged(why) => format!(
            "The Midnight node runs a newer runtime than this version of Metis knows how to submit to \
             ({why}). Nothing was sent. Update Metis."
        ),
        NativeError::Other(why) => format!("Notarize failed: {why}"),
    }
}

/// "1 minute", "N minutes", rounded up.
fn minutes(secs: u64) -> String {
    match secs.div_ceil(60).max(1) {
        1 => "1 minute".into(),
        n => format!("{n} minutes"),
    }
}

/// Where the native backend keeps the ZK parameters, for messages.
pub fn params_dir() -> String {
    #[cfg(feature = "native")]
    if let Some(dir) = crate::native::prover::cache_dir() {
        return dir.display().to_string();
    }
    "~/.cache/midnight/zk-params (or $MIDNIGHT_PP)".into()
}

impl From<SeedError> for NotaryError {
    fn from(e: SeedError) -> Self {
        NotaryError::Seed(e)
    }
}

// ----- configuration -------------------------------------------------------

/// Where the sidecar talks to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoints {
    pub node_url: String,
    /// May hold the Blockfrost token (preprod): never shown.
    pub indexer_url: String,
    /// `None`: the sidecar derives it from `indexer_url`.
    pub indexer_ws_url: Option<String>,
    pub proof_server_url: String,
}

/// The indexer to read a team contract on `network_id` from: the Notarize
/// settings' (with their overrides) when they're for that network, else the
/// network's default. Needs no wallet.
pub fn team_indexer_url(
    settings: &crate::settings::NotarizeSettings,
    network_id: &str,
) -> Result<String, NotaryError> {
    let network = MidnightNetwork::ALL
        .into_iter()
        .find(|n| n.id() == network_id)
        .ok_or_else(|| NotaryError::Config(format!("unknown network {network_id:?}")))?;
    if settings.network == network {
        let current = settings.current();
        if let Some(url) = non_empty(current.indexer_url.as_deref()) {
            return Ok(url.to_string());
        }
        return Ok(
            default_endpoints(network, non_empty(settings.blockfrost_token.as_deref()))?
                .indexer_url,
        );
    }
    Ok(default_endpoints(network, None)?.indexer_url)
}

/// Node and indexer for a team contract on `network_id`, for building calls
/// without a wallet (a member whose fee the team wallet pays).
#[cfg(feature = "native")]
pub fn team_endpoints(
    settings: &crate::settings::NotarizeSettings,
    network_id: &str,
) -> Result<crate::native::Endpoints, NotaryError> {
    let network = MidnightNetwork::ALL
        .into_iter()
        .find(|n| n.id() == network_id)
        .ok_or_else(|| NotaryError::Config(format!("unknown network {network_id:?}")))?;
    let mut e = default_endpoints(
        network,
        if settings.network == network {
            non_empty(settings.blockfrost_token.as_deref())
        } else {
            None
        },
    )?;
    if settings.network == network {
        let current = settings.current();
        if let Some(url) = non_empty(current.node_url.as_deref()) {
            e.node_url = url.into();
        }
        if let Some(url) = non_empty(current.indexer_url.as_deref()) {
            e.indexer_url = url.into();
        }
    }
    Ok(crate::native::Endpoints {
        network_id: network_id.into(),
        node_url: e.node_url,
        indexer_url: e.indexer_url,
        indexer_ws_url: None,
    })
}

/// Built-in defaults. Preview's node and indexer were checked live on
/// 2026-11-19; preprod's are unverified (it goes through Blockfrost).
fn default_endpoints(
    network: MidnightNetwork,
    blockfrost_token: Option<&str>,
) -> Result<Endpoints, NotaryError> {
    const LOCAL_PROOF_SERVER: &str = "http://127.0.0.1:6300";
    Ok(match network {
        MidnightNetwork::Preview => Endpoints {
            node_url: "wss://rpc.preview.midnight.network".into(),
            indexer_url: "https://indexer.preview.midnight.network/api/v4/graphql".into(),
            indexer_ws_url: None,
            proof_server_url: LOCAL_PROOF_SERVER.into(),
        },
        MidnightNetwork::Preprod => {
            let token = blockfrost_token.ok_or_else(|| {
                NotaryError::Config(
                    "Preprod is reached through Blockfrost: enter your Blockfrost project token \
                     (Preferences → Accounts → Midnight → Advanced)."
                        .into(),
                )
            })?;
            if !token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            {
                return Err(NotaryError::Config(
                    "The Blockfrost token contains characters a token can't have.".into(),
                ));
            }
            Endpoints {
                node_url: "wss://rpc.preprod.midnight.network".into(),
                indexer_url: format!(
                    "https://midnight-preprod.blockfrost.io/api/v0?project_id={token}"
                ),
                indexer_ws_url: Some(format!(
                    "wss://midnight-preprod.blockfrost.io/api/v0/ws?project_id={token}"
                )),
                proof_server_url: LOCAL_PROOF_SERVER.into(),
            }
        }
        MidnightNetwork::Undeployed => Endpoints {
            node_url: "ws://127.0.0.1:9944".into(),
            indexer_url: "http://127.0.0.1:8088/api/v4/graphql".into(),
            indexer_ws_url: None,
            proof_server_url: LOCAL_PROOF_SERVER.into(),
        },
    })
}

/// Which backend runs, and what it needs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Backend {
    /// In-process Rust (`src/native`).
    Native,
    /// `node main.js`.
    Sidecar { node: String, main_js: PathBuf },
}

impl Backend {
    pub fn kind(&self) -> NotaryBackend {
        match self {
            Backend::Native => NotaryBackend::Native,
            Backend::Sidecar { .. } => NotaryBackend::Sidecar,
        }
    }
}

/// The backend the settings and [`BACKEND_VAR`] choose.
pub fn chosen_backend(s: &NotarizeSettings) -> Result<NotaryBackend, NotaryError> {
    chosen_backend_with(s, std::env::var(BACKEND_VAR).ok().as_deref())
}

fn chosen_backend_with(
    s: &NotarizeSettings,
    var: Option<&str>,
) -> Result<NotaryBackend, NotaryError> {
    let chosen = match var.map(str::trim).filter(|v| !v.is_empty()) {
        Some("native") => NotaryBackend::Native,
        Some("sidecar") => NotaryBackend::Sidecar,
        Some(other) => {
            return Err(NotaryError::Config(format!(
                "{BACKEND_VAR} must be \"native\" or \"sidecar\", not {other:?}."
            )));
        }
        None => s.backend.unwrap_or(NotaryBackend::BUILT_IN),
    };
    if chosen == NotaryBackend::Native && !cfg!(feature = "native") {
        return Err(NotaryError::Config(
            "This build of Metis has no built-in Notarize backend (built without the `native` \
             feature). Choose the sidecar (settings.json: notarize.backend) or use a full build."
                .into(),
        ));
    }
    Ok(chosen)
}

/// Everything needed to run a backend for one network. Equal configs mean
/// the running backend can stay.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotaryConfig {
    pub network: MidnightNetwork,
    pub endpoints: Endpoints,
    /// Hex, lower case, no prefix. `None`: no contract set (notarizing is
    /// refused, status still works).
    pub contract_address: Option<String>,
    /// The sidecar's private-state store.
    pub data_dir: PathBuf,
    pub backend: Backend,
}

impl NotaryConfig {
    /// The config the settings describe. Checks values, finds the sidecar;
    /// doesn't start anything or touch the network.
    pub fn from_settings(s: &NotarizeSettings, data_dir: &Path) -> Result<Self, NotaryError> {
        let current = s.current();
        let mut endpoints = default_endpoints(s.network, non_empty(s.blockfrost_token.as_deref()))?;
        if let Some(url) = non_empty(current.node_url.as_deref()) {
            check_url("node", url, &["ws://", "wss://"])?;
            endpoints.node_url = url.into();
        }
        if let Some(url) = non_empty(current.indexer_url.as_deref()) {
            check_url("indexer", url, &["http://", "https://"])?;
            endpoints.indexer_url = url.into();
            endpoints.indexer_ws_url = None;
        }
        if let Some(url) = non_empty(current.proof_server_url.as_deref()) {
            check_url("proof server", url, &["http://", "https://"])?;
            endpoints.proof_server_url = url.into();
        }
        let contract_address = match non_empty(current.contract_address.as_deref()) {
            Some(c) => Some(normalize_contract(c)?),
            None => default_contract(s.network).map(str::to_string),
        };
        let backend = match chosen_backend(s)? {
            NotaryBackend::Native => Backend::Native,
            NotaryBackend::Sidecar => Backend::Sidecar {
                node: locate_node(s),
                main_js: locate_sidecar(s)?,
            },
        };
        Ok(Self {
            network: s.network,
            endpoints,
            contract_address,
            data_dir: data_dir.join("midnight").join(s.network.id()),
            backend,
        })
    }

    /// The indexer to check transactions with (the same one the sidecar uses).
    pub fn indexer(&self) -> Result<indexer::Endpoint, NotaryError> {
        indexer::Endpoint::custom(&self.endpoints.indexer_url)
            .map(|e| e.with_secret_query("project_id"))
            .map_err(|e| NotaryError::Config(format!("{e:#}")))
    }

    /// `init` parameters, seed excluded.
    fn init_params(&self) -> Value {
        let mut p = json!({
            "networkId": self.network.id(),
            "nodeUrl": self.endpoints.node_url,
            "indexerUrl": self.endpoints.indexer_url,
            "proofServerUrl": self.endpoints.proof_server_url,
            "dataDir": self.data_dir.to_string_lossy(),
        });
        if let Some(ws) = &self.endpoints.indexer_ws_url {
            p["indexerWsUrl"] = json!(ws);
        }
        if let Some(c) = &self.contract_address {
            p["contractAddress"] = json!(c);
        }
        p
    }
}

fn check_url(what: &str, url: &str, schemes: &[&str]) -> Result<(), NotaryError> {
    if schemes.iter().any(|s| url.starts_with(s)) && url.len() > 8 {
        Ok(())
    } else {
        Err(NotaryError::Config(format!(
            "The {what} URL must start with {}: {url:?}",
            schemes.join(" or ")
        )))
    }
}

/// A contract address as the indexer writes it: hex, lower case, no `0x`.
pub fn normalize_contract(address: &str) -> Result<String, NotaryError> {
    let hex = address.trim();
    let hex = hex.strip_prefix("0x").unwrap_or(hex).to_ascii_lowercase();
    if hex.is_empty()
        || !hex.len().is_multiple_of(2)
        || hex.len() > 128
        || !hex.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(NotaryError::Config(format!(
            "The notary contract address must be hex: {address:?}"
        )));
    }
    Ok(hex)
}

/// The `node` binary: the setting, then `METIS_NODE`, then `node` on `PATH`.
pub fn locate_node(s: &NotarizeSettings) -> String {
    non_empty(s.node_path.as_deref())
        .map(str::to_string)
        .or_else(|| {
            std::env::var(NODE_VAR)
                .ok()
                .filter(|v| !v.trim().is_empty())
        })
        .unwrap_or_else(|| "node".into())
}

/// The sidecar's `main.js`: the setting, then `METIS_SIDECAR` (both must
/// exist), then the packaged copy next to the binary (`sidecar/main.js`, or
/// `../lib/metis/sidecar/main.js` in a `/usr`-style layout), then the
/// repository's build (`midnight/sidecar/dist/main.js`) for development.
pub fn locate_sidecar(s: &NotarizeSettings) -> Result<PathBuf, NotaryError> {
    let explicit = non_empty(s.sidecar_path.as_deref())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os(SIDECAR_VAR)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        });
    if let Some(path) = explicit {
        return if path.is_file() {
            Ok(path)
        } else {
            Err(NotaryError::SidecarMissing { tried: vec![path] })
        };
    }
    let mut tried = Vec::new();
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Path::to_path_buf))
    {
        tried.push(dir.join("sidecar").join("main.js"));
        tried.push(
            dir.join("..")
                .join("lib")
                .join("metis")
                .join("sidecar")
                .join("main.js"),
        );
    }
    tried.push(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../midnight")
            .join("sidecar")
            .join("dist")
            .join("main.js"),
    );
    tried
        .iter()
        .find(|p| p.is_file())
        .cloned()
        .ok_or(NotaryError::SidecarMissing { tried })
}

/// `node --version` must be at least [`NODE_MAJOR`].
fn check_node(node: &str) -> Result<(), NotaryError> {
    let out = std::process::Command::new(node)
        .arg("--version")
        .output()
        .map_err(|e| NotaryError::NodeMissing {
            node: node.into(),
            why: e.to_string(),
        })?;
    let version = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let major = version
        .trim_start_matches('v')
        .split('.')
        .next()
        .and_then(|m| m.parse::<u32>().ok());
    match major {
        Some(m) if m >= NODE_MAJOR => Ok(()),
        Some(_) => Err(NotaryError::NodeTooOld {
            node: node.into(),
            version,
        }),
        None => Err(NotaryError::NodeMissing {
            node: node.into(),
            why: format!("unexpected version output {version:?}"),
        }),
    }
}

// ----- the sidecar's life --------------------------------------------------

/// Starts a sidecar process. The real one runs `node main.js`; tests run a
/// shell script that speaks the protocol.
pub trait Launch: Send + Sync {
    /// Cheap checks before starting (Node present and new enough…).
    fn preflight(&self) -> Result<(), NotaryError>;
    fn launch(&self) -> Result<(Sidecar, Receiver<Notification>), NotaryError>;
}

/// `node <main.js>`, stderr captured into the log.
pub struct NodeLauncher {
    pub node: String,
    pub main_js: PathBuf,
}

impl Launch for NodeLauncher {
    fn preflight(&self) -> Result<(), NotaryError> {
        if !self.main_js.is_file() {
            return Err(NotaryError::SidecarMissing {
                tried: vec![self.main_js.clone()],
            });
        }
        check_node(&self.node)
    }

    fn launch(&self) -> Result<(Sidecar, Receiver<Notification>), NotaryError> {
        Sidecar::spawn_with(&self.node, &[self.main_js.as_os_str()], Stderr::Capture).map_err(|e| {
            NotaryError::NodeMissing {
                node: self.node.clone(),
                why: format!("{e:#}"),
            }
        })
    }
}

/// Any program with arguments (tests).
#[cfg(test)]
pub struct CommandLauncher {
    pub program: String,
    pub args: Vec<OsString>,
}

#[cfg(test)]
impl Launch for CommandLauncher {
    fn preflight(&self) -> Result<(), NotaryError> {
        Ok(())
    }

    fn launch(&self) -> Result<(Sidecar, Receiver<Notification>), NotaryError> {
        let args: Vec<&std::ffi::OsStr> = self.args.iter().map(OsString::as_os_str).collect();
        Sidecar::spawn_with(&self.program, &args, Stderr::Capture)
            .map_err(|e| NotaryError::Crashed(format!("{e:#}")))
    }
}

/// Waits between start attempts: `base`, doubling per consecutive failure,
/// at most `max`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Backoff {
    pub base: Duration,
    pub max: Duration,
}

impl Default for Backoff {
    fn default() -> Self {
        Self {
            base: Duration::from_secs(2),
            max: Duration::from_secs(300),
        }
    }
}

impl Backoff {
    /// The wait after `failures` consecutive failures (at least 1).
    pub fn delay(&self, failures: u32) -> Duration {
        let doublings = failures.saturating_sub(1).min(20);
        self.base.saturating_mul(1 << doublings).min(self.max)
    }
}

/// What `init` answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InitInfo {
    pub network: String,
    pub address: String,
    pub contract_address: Option<String>,
}

/// Where the sidecar stands, for the UI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Not started yet (it starts on the first call).
    Idle,
    Starting,
    Ready(InitInfo),
    /// A start failed or it crashed; the next attempt waits.
    Waiting {
        retry_in: Duration,
        error: NotaryError,
    },
    /// Needs the user to change something (see [`NotaryError::is_permanent`]).
    Failed(NotaryError),
    Stopped,
}

enum State {
    Idle,
    Starting,
    Ready(Arc<Sidecar>, InitInfo),
    Waiting { until: Instant, error: NotaryError },
    Failed(NotaryError),
    Stopped,
}

struct Inner {
    state: State,
    /// Consecutive failed starts or crashes.
    failures: u32,
}

/// The sidecar for one [`NotaryConfig`]. Every method blocks; share it in an
/// `Arc` and call it from background threads. Calls may overlap.
pub struct SidecarNotary {
    config: NotaryConfig,
    launcher: Box<dyn Launch>,
    seeds: Box<dyn SeedStore>,
    backoff: Backoff,
    on_notification: Arc<dyn Fn(Notification) + Send + Sync>,
    inner: Mutex<Inner>,
    changed: Condvar,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl SidecarNotary {
    /// A notary for `config` running the real sidecar with the seed from
    /// the OS keyring (or the development seed file, see [`seed::store_for`]).
    pub fn for_config(
        config: NotaryConfig,
        on_notification: Arc<dyn Fn(Notification) + Send + Sync>,
    ) -> Result<Self, NotaryError> {
        let Backend::Sidecar { node, main_js } = &config.backend else {
            return Err(NotaryError::Config("not a sidecar configuration".into()));
        };
        let seeds = seed::store_for(config.network.id())?;
        let launcher = Box::new(NodeLauncher {
            node: node.clone(),
            main_js: main_js.clone(),
        });
        Ok(Self::new(
            config,
            launcher,
            seeds,
            Backoff::default(),
            on_notification,
        ))
    }

    pub fn new(
        config: NotaryConfig,
        launcher: Box<dyn Launch>,
        seeds: Box<dyn SeedStore>,
        backoff: Backoff,
        on_notification: Arc<dyn Fn(Notification) + Send + Sync>,
    ) -> Self {
        Self {
            config,
            launcher,
            seeds,
            backoff,
            on_notification,
            inner: Mutex::new(Inner {
                state: State::Idle,
                failures: 0,
            }),
            changed: Condvar::new(),
        }
    }

    pub fn config(&self) -> &NotaryConfig {
        &self.config
    }

    /// Where it stands. Never blocks on the sidecar.
    pub fn phase(&self) -> Phase {
        let inner = lock(&self.inner);
        match &inner.state {
            State::Idle => Phase::Idle,
            State::Starting => Phase::Starting,
            State::Ready(s, _) if s.has_exited() => Phase::Waiting {
                retry_in: Duration::ZERO,
                error: NotaryError::Crashed(s.stderr_tail()),
            },
            State::Ready(_, info) => Phase::Ready(info.clone()),
            State::Waiting { until, error } => Phase::Waiting {
                retry_in: until.saturating_duration_since(Instant::now()),
                error: error.clone(),
            },
            State::Failed(e) => Phase::Failed(e.clone()),
            State::Stopped => Phase::Stopped,
        }
    }

    /// Forget a failure and allow an immediate start (the user pressed
    /// "Try again", or fixed something).
    pub fn retry_now(&self) {
        let mut inner = lock(&self.inner);
        if matches!(inner.state, State::Waiting { .. } | State::Failed(_)) {
            inner.state = State::Idle;
            inner.failures = 0;
        }
    }

    /// The wallet seed, made on first use (keyring access: may block).
    pub fn seed(&self) -> Result<seed::Seed, NotaryError> {
        Ok(seed::load_or_create(self.seeds.as_ref())?)
    }

    /// Replace the wallet seed (restore from a recovery phrase). The running
    /// sidecar is stopped; the next call starts one with the new wallet.
    pub fn replace_seed(&self, new: &seed::Seed) -> Result<(), NotaryError> {
        self.seeds.save(new)?;
        let old = {
            let mut inner = lock(&self.inner);
            inner.failures = 0;
            std::mem::replace(&mut inner.state, State::Idle)
        };
        if let State::Ready(s, _) = old {
            let _ = s.shutdown(Duration::from_secs(10));
        }
        Ok(())
    }

    /// The running sidecar, started first if needed. Waits while another
    /// thread starts it. Fails at once while backing off.
    fn client(&self) -> Result<Arc<Sidecar>, NotaryError> {
        let mut inner = lock(&self.inner);
        loop {
            let crashed = match &inner.state {
                State::Ready(s, _) if !s.has_exited() => return Ok(s.clone()),
                State::Ready(s, _) => Some(s.stderr_tail()),
                State::Starting => {
                    inner = self
                        .changed
                        .wait(inner)
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    continue;
                }
                State::Waiting { until, error } => {
                    let now = Instant::now();
                    if now < *until {
                        return Err(NotaryError::Backoff {
                            retry_in: *until - now,
                            last: Box::new(error.clone()),
                        });
                    }
                    None
                }
                State::Failed(e) => return Err(e.clone()),
                State::Stopped => return Err(NotaryError::Disabled),
                State::Idle => None,
            };
            if let Some(stderr) = crashed {
                self.fail(&mut inner, NotaryError::Crashed(stderr));
                continue;
            }
            break;
        }
        inner.state = State::Starting;
        drop(inner);

        let started = self.start_once();

        let mut inner = lock(&self.inner);
        let result = if matches!(inner.state, State::Stopped) {
            // shutdown() ran meanwhile.
            if let Ok((s, _)) = &started {
                s.kill();
            }
            Err(NotaryError::Disabled)
        } else {
            match started {
                Ok((s, info)) => {
                    log::info!(
                        "notarize: sidecar ready on {} ({})",
                        info.network,
                        info.address
                    );
                    inner.failures = 0;
                    inner.state = State::Ready(s.clone(), info);
                    Ok(s)
                }
                Err(e) => {
                    log::warn!("notarize: starting the sidecar failed ({}): {e}", e.code());
                    self.fail(&mut inner, e.clone());
                    Err(e)
                }
            }
        };
        self.changed.notify_all();
        result
    }

    /// Record a failure: wait before the next attempt, or stop trying.
    fn fail(&self, inner: &mut Inner, error: NotaryError) {
        if error.is_permanent() {
            inner.state = State::Failed(error);
            return;
        }
        inner.failures += 1;
        inner.state = State::Waiting {
            until: Instant::now() + self.backoff.delay(inner.failures),
            error,
        };
    }

    /// Preflight, seed, process, `init`.
    fn start_once(&self) -> Result<(Arc<Sidecar>, InitInfo), NotaryError> {
        self.launcher.preflight()?;
        let seed = self.seed()?;
        let (sidecar, notifications) = self.launcher.launch()?;
        let sidecar = Arc::new(sidecar);
        let forward = self.on_notification.clone();
        let _ = std::thread::Builder::new()
            .name("sidecar-notifications".into())
            .spawn(move || {
                for n in notifications {
                    forward(n);
                }
            });
        let mut params = self.config.init_params();
        params["seed"] = json!(seed.to_hex());
        drop(seed);
        let answer = sidecar.call_timeout("init", params, Some(timeout_for("init")));
        let result = match answer {
            Ok(Ok(v)) => parse_init(&v),
            Ok(Err(e)) => Err(NotaryError::Rpc(e)),
            Err(e) => Err(transport_error(e)),
        };
        match result {
            Ok(info) => Ok((sidecar, info)),
            Err(e) => {
                sidecar.kill();
                Err(e)
            }
        }
    }

    /// Call a method on the running sidecar (starting it if needed).
    pub fn call(&self, method: &str, params: Value) -> Result<Value, NotaryError> {
        let s = self.client()?;
        match s.call_timeout(method, params, Some(timeout_for(method))) {
            Ok(Ok(v)) => Ok(v),
            Ok(Err(e)) => Err(NotaryError::Rpc(e)),
            Err(e) => {
                let err = transport_error(e);
                if matches!(err, NotaryError::Crashed(_)) {
                    let mut inner = lock(&self.inner);
                    if matches!(&inner.state, State::Ready(cur, _) if Arc::ptr_eq(cur, &s)) {
                        self.fail(&mut inner, err.clone());
                    }
                }
                Err(err)
            }
        }
    }

    /// Wallet and proof server status. Read-only, so if a running sidecar
    /// crashes during the call, it's restarted and asked once more at once.
    /// A failed start isn't retried here: that waits for the backoff.
    pub fn status(&self) -> Result<WalletStatus, NotaryError> {
        let was_ready = matches!(self.phase(), Phase::Ready(_));
        let v = match self.call("status", json!({})) {
            Err(NotaryError::Crashed(_)) if was_ready => {
                self.retry_now();
                self.call("status", json!({}))?
            }
            other => other?,
        };
        WalletStatus::parse(&v)
    }

    /// The address to fund and the faucet page.
    pub fn funding_info(&self) -> Result<FundingInfo, NotaryError> {
        let v = self.call("fundingInfo", json!({}))?;
        Ok(FundingInfo {
            address: str_field(&v, "address")?,
            faucet_url: v
                .get("faucetUrl")
                .and_then(Value::as_str)
                .map(str::to_string),
        })
    }

    /// Register unregistered NIGHT for DUST. Returns how many UTXOs.
    pub fn register_dust(&self) -> Result<u64, NotaryError> {
        let v = self.call("registerDust", json!({}))?;
        Ok(v.get("registered").and_then(Value::as_u64).unwrap_or(0))
    }

    /// Deploy a notary contract with the sidecar (it refuses unless the
    /// network is `undeployed`). Returns its address.
    pub fn deploy(&self) -> Result<String, NotaryError> {
        let v = self.call("deploy", json!({}))?;
        str_field(&v, "contractAddress")
    }

    /// Record `commitment` on-chain and wait for its block. Not retried
    /// after a crash: the transaction may be in flight; the resume logic
    /// looks it up instead.
    pub fn notarize(&self, commitment: &[u8; 32]) -> Result<NotarizeOutcome, NotaryError> {
        let v = self.call(
            "notarize",
            json!({ "commitment": notary::to_hex(commitment) }),
        )?;
        NotarizeOutcome::parse(&v)
    }

    /// Stop the sidecar (asked politely, killed after `grace`). Later calls
    /// answer [`NotaryError::Disabled`].
    pub fn shutdown(&self, grace: Duration) {
        let old = {
            let mut inner = lock(&self.inner);
            std::mem::replace(&mut inner.state, State::Stopped)
        };
        self.changed.notify_all();
        if let State::Ready(s, _) = old
            && let Err(e) = s.shutdown(grace)
        {
            log::warn!("notarize: stopping the sidecar: {e:#}");
        }
    }
}

impl Drop for SidecarNotary {
    fn drop(&mut self) {
        if let State::Ready(s, _) = &lock(&self.inner).state {
            s.kill();
        }
    }
}

// ----- the backend boundary ------------------------------------------------

/// Where a notarization is (native backend; the sidecar only reports
/// [`Event::Submitted`]).
#[cfg_attr(not(feature = "native"), allow(dead_code))] // made by the native backend
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Syncing,
    Proving,
    Submitted,
    Included,
}

impl Step {
    /// For the notarization list and the status bar.
    pub fn label(self) -> &'static str {
        match self {
            Step::Syncing => "Syncing the wallet…",
            Step::Proving => "Proving…",
            Step::Submitted => "Submitted, waiting for a block…",
            Step::Included => "In a block, confirming…",
        }
    }
}

/// What a backend reports while it works.
#[cfg_attr(not(feature = "native"), allow(dead_code))] // made by the native backend
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Progress {
        commitment: [u8; 32],
        step: Step,
    },
    /// The transaction was handed to the network. Record its hash at once:
    /// after a crash it's how the notarization is found again.
    Submitted(Submitted),
}

pub type OnEvent = Arc<dyn Fn(Event) + Send + Sync>;

/// Why a deploy on `network` is refused, if it is: anywhere but the local
/// devnet, unless the user asked explicitly (`public`).
pub fn deploy_refusal(network: MidnightNetwork, public: bool) -> Option<NotaryError> {
    (network != MidnightNetwork::Undeployed && !public).then(|| {
        NotaryError::Config(format!(
            "Deploying a notary contract on {} is refused by default: a contract there is permanent and \
             public, and costs DUST. Use the network's shared notary contract, or pass \
             --on-public-network to deploy anyway.",
            network.label()
        ))
    })
}

/// The shared notary contract on Preview, deployed by Metis's Preview test
/// wallet on 2026-11-20 (block 189288, transaction `387ee753…eb6b`): the
/// notary with the circuit compiled into this Metis and an empty maintenance
/// authority, so it can never be changed. Anyone may notarize with it.
pub const PREVIEW_NOTARY: &str = "ad996520e6e1fb551a544ecd373267aafbdd7407cdd1b68933bab1e132df57db";

/// The notary contract Metis uses on a network when the settings name none.
pub fn default_contract(network: MidnightNetwork) -> Option<&'static str> {
    match network {
        MidnightNetwork::Preview => Some(PREVIEW_NOTARY),
        MidnightNetwork::Preprod | MidnightNetwork::Undeployed => None,
    }
}

/// [`default_contract`] by network id (`preview`…).
#[cfg_attr(not(feature = "native"), allow(dead_code))] // used by the native dev config
pub fn default_contract_for(network_id: &str) -> Option<&'static str> {
    MidnightNetwork::ALL
        .into_iter()
        .find(|n| n.id() == network_id)
        .and_then(default_contract)
}

/// The faucet page of a test network.
#[cfg_attr(not(feature = "native"), allow(dead_code))] // made by the native backend
pub fn faucet_url(network: MidnightNetwork) -> Option<&'static str> {
    match network {
        MidnightNetwork::Preview => Some("https://faucet.preview.midnight.network/"),
        MidnightNetwork::Preprod => Some("https://faucet.preprod.midnight.network/"),
        MidnightNetwork::Undeployed => None,
    }
}

/// The app's notary: the configured backend behind one interface. Every
/// method blocks; share it in an `Arc` and call it from background threads.
pub struct Notary(Engine);

enum Engine {
    Sidecar(Box<SidecarNotary>),
    #[cfg(feature = "native")]
    Native(Box<crate::notarize_native::NativeNotary>),
}

macro_rules! each {
    ($self:ident, $n:ident => $e:expr) => {
        match &$self.0 {
            Engine::Sidecar($n) => $e,
            #[cfg(feature = "native")]
            Engine::Native($n) => $e,
        }
    };
}

impl Notary {
    /// The backend `config` names, with the seed from the OS keyring (or the
    /// development seed file, see [`seed::store_for`]). Starts nothing yet.
    pub fn for_config(config: NotaryConfig, on_event: OnEvent) -> Result<Self, NotaryError> {
        match &config.backend {
            Backend::Sidecar { .. } => {
                let forward = Arc::new(move |n: Notification| {
                    if let Some(s) = Submitted::from_notification(&n) {
                        on_event(Event::Submitted(s));
                    }
                });
                Ok(Self(Engine::Sidecar(Box::new(SidecarNotary::for_config(
                    config, forward,
                )?))))
            }
            #[cfg(feature = "native")]
            Backend::Native => Ok(Self(Engine::Native(Box::new(
                crate::notarize_native::NativeNotary::for_config(config, on_event)?,
            )))),
            #[cfg(not(feature = "native"))]
            Backend::Native => Err(NotaryError::Config(
                "This build of Metis has no built-in Notarize backend.".into(),
            )),
        }
    }

    pub fn kind(&self) -> NotaryBackend {
        self.config().backend.kind()
    }

    pub fn config(&self) -> &NotaryConfig {
        each!(self, n => n.config())
    }

    /// Where it stands. Never blocks on the network.
    pub fn phase(&self) -> Phase {
        each!(self, n => n.phase())
    }

    /// Forget a failure and allow an immediate start.
    pub fn retry_now(&self) {
        each!(self, n => n.retry_now())
    }

    /// The wallet seed, made on first use (keyring access: may block).
    pub fn seed(&self) -> Result<seed::Seed, NotaryError> {
        each!(self, n => n.seed())
    }

    /// Replace the wallet seed (restore from a recovery phrase).
    pub fn replace_seed(&self, new: &seed::Seed) -> Result<(), NotaryError> {
        each!(self, n => n.replace_seed(new))
    }

    /// The wallet as the chain sees it (and the proof server, for the sidecar).
    pub fn status(&self) -> Result<WalletStatus, NotaryError> {
        each!(self, n => n.status())
    }

    /// The address to fund and the faucet page.
    pub fn funding_info(&self) -> Result<FundingInfo, NotaryError> {
        each!(self, n => n.funding_info())
    }

    /// Register unregistered NIGHT for DUST. Returns how many UTXOs.
    pub fn register_dust(&self) -> Result<u64, NotaryError> {
        each!(self, n => n.register_dust())
    }

    /// Record `commitment` on-chain and wait for its block. Not retried
    /// after a crash: the transaction may be in flight; the resume logic
    /// looks it up instead.
    pub fn notarize(&self, commitment: &[u8; 32]) -> Result<NotarizeOutcome, NotaryError> {
        each!(self, n => n.notarize(commitment))
    }

    /// Deploy a new notary contract for this network and wait for its block.
    /// Returns its address (hex); the caller stores it in the settings.
    /// Refused on a public network unless `public` says the user asked for
    /// it explicitly: a contract there is permanent and costs real DUST.
    pub fn deploy(&self, public: bool) -> Result<String, NotaryError> {
        if let Some(why) = deploy_refusal(self.config().network, public) {
            return Err(why);
        }
        each!(self, n => n.deploy())
    }

    /// Deploy a team contract (`docs/TEAMS.md` §3.3) from the Notarize
    /// wallet. Returns its address. Native backend only.
    #[cfg(feature = "native")]
    pub fn team_deploy(
        &self,
        genesis: &crate::team::program::TeamGenesis,
        resume: Option<&str>,
        on_address: &(dyn Fn(&str) + Sync),
    ) -> Result<String, NotaryError> {
        match &self.0 {
            Engine::Native(n) => n.team_deploy(genesis, resume, on_address),
            Engine::Sidecar(_) => Err(NotaryError::Config(
                "Teams on Midnight need the built-in Notarize engine.".into(),
            )),
        }
    }

    /// Call a team contract from the Notarize wallet (see
    /// `native::team_call_synced`). Returns the transaction hash.
    #[cfg(feature = "native")]
    pub fn team_call(
        &self,
        address: [u8; 32],
        build: &dyn Fn(
            u64,
            &crate::team::contract::TeamState,
        ) -> anyhow::Result<crate::team::program::Action>,
    ) -> Result<(String, i64, i64), NotaryError> {
        match &self.0 {
            Engine::Native(n) => n.team_call(address, build),
            Engine::Sidecar(_) => Err(NotaryError::Config(
                "Teams on Midnight need the built-in Notarize engine.".into(),
            )),
        }
    }

    /// Habit stakes (docs/HABITS.md §9.4): deploy a stake contract.
    #[cfg(feature = "native")]
    pub fn stake_deploy(&self) -> Result<String, NotaryError> {
        match &self.0 {
            Engine::Native(n) => n.stake_deploy(),
            Engine::Sidecar(_) => Err(NotaryError::Config(
                "Stakes need the built-in Notarize engine.".into(),
            )),
        }
    }

    #[cfg(feature = "native")]
    pub fn stake_create(
        &self,
        address: &str,
        req: &crate::native::stake::StakeRequest,
    ) -> Result<([u8; 32], crate::native::stake::StakeLanded), NotaryError> {
        match &self.0 {
            Engine::Native(n) => n.stake_create(address, req),
            Engine::Sidecar(_) => Err(NotaryError::Config(
                "Stakes need the built-in Notarize engine.".into(),
            )),
        }
    }

    #[cfg(feature = "native")]
    pub fn stake_call(
        &self,
        address: &str,
        action: crate::stake::program::Action,
    ) -> Result<crate::native::stake::StakeLanded, NotaryError> {
        match &self.0 {
            Engine::Native(n) => n.stake_call(address, action),
            Engine::Sidecar(_) => Err(NotaryError::Config(
                "Stakes need the built-in Notarize engine.".into(),
            )),
        }
    }

    #[cfg(feature = "native")]
    pub fn stake_view(
        &self,
        address: &str,
    ) -> Result<crate::native::stake::StakeContractView, NotaryError> {
        match &self.0 {
            Engine::Native(n) => n.stake_view(address),
            Engine::Sidecar(_) => Err(NotaryError::Config(
                "Stakes need the built-in Notarize engine.".into(),
            )),
        }
    }

    /// Pay for a team member's sealed, unpaid call (`native::sponsor`), if it
    /// only calls `contract`'s `entry_points`. Returns the tx hash.
    #[cfg(feature = "native")]
    pub fn team_sponsor(
        &self,
        member_tx: &[u8],
        contract: [u8; 32],
        entry_points: &[&str],
    ) -> Result<String, NotaryError> {
        match &self.0 {
            Engine::Native(n) => n.team_sponsor(member_tx, contract, entry_points),
            Engine::Sidecar(_) => Err(NotaryError::Config(
                "Teams on Midnight need the built-in Notarize engine.".into(),
            )),
        }
    }

    /// Stop (the sidecar is asked politely, killed after `grace`). Later
    /// calls answer [`NotaryError::Disabled`].
    pub fn shutdown(&self, grace: Duration) {
        each!(self, n => n.shutdown(grace))
    }
}

fn transport_error(e: TransportError) -> NotaryError {
    match e {
        TransportError::Exited { stderr } => NotaryError::Crashed(stderr),
        TransportError::Timeout { method, after } => NotaryError::Timeout { method, after },
        TransportError::Io(why) => NotaryError::Crashed(why),
    }
}

fn str_field(v: &Value, key: &str) -> Result<String, NotaryError> {
    v.get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| NotaryError::Unexpected(format!("no {key} in {v}")))
}

fn parse_init(v: &Value) -> Result<InitInfo, NotaryError> {
    Ok(InitInfo {
        network: str_field(v, "network")?,
        address: str_field(v, "address")?,
        contract_address: v
            .get("contractAddress")
            .and_then(Value::as_str)
            .map(str::to_string),
    })
}

// ----- answers -------------------------------------------------------------

/// `status`. Balances in the smallest units, as decimal strings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WalletStatus {
    pub network: String,
    pub address: String,
    pub contract_address: Option<String>,
    pub synced: bool,
    /// `None`: no proof server involved (native backend).
    pub proof_server: Option<bool>,
    /// STAR (10⁻⁶ NIGHT). `None`: not tracked.
    pub night: Option<u128>,
    /// SPECK (10⁻¹⁵ DUST).
    pub dust: u128,
    pub unregistered_night_utxos: u64,
}

impl WalletStatus {
    fn parse(v: &Value) -> Result<Self, NotaryError> {
        let amount = |key: &str| -> Result<u128, NotaryError> {
            let raw = v.pointer(&format!("/balances/{key}"));
            raw.and_then(|r| match r {
                Value::String(s) => s.parse().ok(),
                Value::Number(n) => n.as_u64().map(u128::from),
                _ => None,
            })
            .ok_or_else(|| NotaryError::Unexpected(format!("no {key} balance in {v}")))
        };
        Ok(Self {
            network: str_field(v, "network")?,
            address: str_field(v, "address")?,
            contract_address: v
                .get("contractAddress")
                .and_then(Value::as_str)
                .map(str::to_string),
            synced: v.get("synced").and_then(Value::as_bool).unwrap_or(false),
            proof_server: Some(
                v.get("proofServer")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            ),
            night: Some(amount("night")?),
            dust: amount("dust")?,
            unregistered_night_utxos: v
                .get("unregisteredNightUtxos")
                .and_then(Value::as_u64)
                .unwrap_or(0),
        })
    }

    /// Why notarizing would fail right now, if it would.
    pub fn not_ready_reason(&self, has_contract: bool) -> Option<&'static str> {
        if !has_contract {
            Some("no notary contract is set for this network")
        } else if self.proof_server == Some(false) {
            Some("the proof server isn't running")
        } else if !self.synced {
            Some("the wallet is still syncing")
        } else if self.night == Some(0) && self.dust == 0 {
            // DUST left from NIGHT sent away still pays.
            Some("the wallet has no tNIGHT yet")
        } else if self.dust == 0 {
            Some("the wallet has no DUST yet")
        } else {
            None
        }
    }
}

/// `fundingInfo`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FundingInfo {
    pub address: String,
    pub faucet_url: Option<String>,
}

/// `amount` of a token with `decimals` decimals, trailing zeros trimmed:
/// `format_amount(1_500_000, 6)` is `"1.5"`.
pub fn format_amount(amount: u128, decimals: u32) -> String {
    let unit = 10u128.pow(decimals);
    let whole = amount / unit;
    let frac = amount % unit;
    let whole = whole.to_string();
    let mut grouped = String::new();
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(c);
    }
    if frac == 0 {
        return grouped;
    }
    let frac = format!("{frac:0width$}", width = decimals as usize);
    // Four significant decimals are plenty for a balance.
    let frac = frac.get(..4).unwrap_or(&frac).trim_end_matches('0');
    if frac.is_empty() {
        grouped
    } else {
        format!("{grouped}.{frac}")
    }
}

/// `notarize`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotarizeOutcome {
    Recorded(NotarizationTx),
    /// The commitment was already in the contract (no transaction sent).
    AlreadyNotarized,
}

impl NotarizeOutcome {
    fn parse(v: &Value) -> Result<Self, NotaryError> {
        if v.get("alreadyNotarized") == Some(&Value::Bool(true)) {
            return Ok(Self::AlreadyNotarized);
        }
        let tx = NotarizationTx {
            tx_hash: Some(str_field(v, "txHash")?),
            block_height: Some(
                v.get("blockHeight")
                    .and_then(Value::as_i64)
                    .ok_or_else(|| NotaryError::Unexpected(format!("no blockHeight in {v}")))?,
            ),
            block_time_ms: v.get("blockTimeMs").and_then(Value::as_i64),
        };
        Ok(Self::Recorded(tx))
    }
}

/// A `submitted` notification: the transaction hash, before inclusion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Submitted {
    pub commitment: [u8; 32],
    pub tx_hash: String,
}

impl Submitted {
    pub fn from_notification(n: &Notification) -> Option<Self> {
        if n.method != "submitted" {
            return None;
        }
        let commitment = notary::from_hex32(n.params.get("commitment")?.as_str()?).ok()?;
        let tx_hash = n.params.get("txHash")?.as_str()?.to_string();
        Some(Self {
            commitment,
            tx_hash,
        })
    }
}

// ----- records -------------------------------------------------------------

/// Store a new `pending` notarization of `target` for the configured
/// network and contract. Nothing is sent. Refused without a contract.
pub fn prepare(
    store: &mut Store,
    target: Target,
    config: &NotaryConfig,
) -> anyhow::Result<notary::PendingNotarization> {
    let contract = config
        .contract_address
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!(NotaryError::Rpc(no_contract())))?;
    notary::prepare_on(store, target, config.network.id(), contract)
}

fn no_contract() -> RpcError {
    RpcError {
        code: -32015,
        name: "NO_CONTRACT".into(),
        message: "no notary contract address is set".into(),
    }
}

/// Record a `submitted` notification: the row now has a transaction hash.
/// Returns the row's id, if a row has this commitment.
pub fn record_submitted(store: &mut Store, s: &Submitted) -> anyhow::Result<Option<Id>> {
    let Some(n) = store
        .notarizations
        .iter()
        .find(|n| n.commitment == s.commitment)
    else {
        return Ok(None);
    };
    if n.status == NotarizationStatus::Confirmed {
        return Ok(Some(n.id));
    }
    let id = n.id;
    store.update_notarization(
        id,
        NotarizationStatus::Submitted,
        &NotarizationTx {
            tx_hash: Some(s.tx_hash.clone()),
            ..Default::default()
        },
        None,
    )?;
    Ok(Some(id))
}

/// What became of a row after an answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Recorded {
    Confirmed {
        block_height: i64,
        block_time_ms: Option<i64>,
    },
    /// It has a transaction hash but no confirmation: looked up later.
    AwaitingLookup,
    Failed(String),
}

/// Record the answer to `notarize` for row `id`.
///
/// - A block: `confirmed`.
/// - Already notarized: if the row knows its transaction (from `submitted`),
///   it stays `submitted` and is looked up; otherwise it's `failed`: the
///   commitment is on-chain but Metis doesn't know which transaction put it
///   there, so no proof can be made.
/// - An error: `failed`, unless the transaction was already handed over
///   (then it stays `submitted` and is looked up).
pub fn record_outcome(
    store: &mut Store,
    id: Id,
    outcome: &Result<NotarizeOutcome, NotaryError>,
) -> anyhow::Result<Recorded> {
    let known_tx = store
        .notarization(id)
        .ok_or_else(|| anyhow::anyhow!("no notarization with id {id}"))?
        .tx_hash
        .clone();
    let submitted = |store: &mut Store| -> anyhow::Result<Recorded> {
        store.update_notarization(
            id,
            NotarizationStatus::Submitted,
            &NotarizationTx {
                tx_hash: known_tx.clone(),
                ..Default::default()
            },
            None,
        )?;
        Ok(Recorded::AwaitingLookup)
    };
    match outcome {
        Ok(NotarizeOutcome::Recorded(tx)) => {
            store.update_notarization(id, NotarizationStatus::Confirmed, tx, None)?;
            Ok(Recorded::Confirmed {
                block_height: tx.block_height.unwrap_or_default(),
                block_time_ms: tx.block_time_ms,
            })
        }
        Ok(NotarizeOutcome::AlreadyNotarized) if known_tx.is_some() => submitted(store),
        Ok(NotarizeOutcome::AlreadyNotarized) => {
            let why = "This fingerprint is already on-chain, but Metis didn't capture the \
                       transaction that recorded it, so it can't make a proof. Notarize again \
                       (a new snapshot gets a new fingerprint).";
            store.update_notarization(
                id,
                NotarizationStatus::Failed,
                &NotarizationTx::default(),
                Some(why),
            )?;
            Ok(Recorded::Failed(why.into()))
        }
        Err(_) if known_tx.is_some() => submitted(store),
        Err(e) => {
            let why = e.to_string();
            store.update_notarization(
                id,
                NotarizationStatus::Failed,
                &NotarizationTx::default(),
                Some(&why),
            )?;
            Ok(Recorded::Failed(why))
        }
    }
}

/// What to do with an unfinished row after a restart.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResumeStep {
    /// Ask the indexer whether its transaction made it.
    Lookup {
        id: Id,
        tx_hash: String,
        commitment: [u8; 32],
    },
    /// Never handed over (or lost): send it again. The sidecar checks the
    /// contract first, so a commitment already on-chain isn't sent twice.
    Resubmit { id: Id, commitment: [u8; 32] },
}

/// A transaction not seen after this long has expired (the sidecar sets a
/// one-hour TTL) and is sent again.
pub const SUBMITTED_EXPIRY: chrono::TimeDelta = chrono::TimeDelta::minutes(75);

/// Unfinished rows (`pending`, `submitted`) of the configured network and
/// contract, and what to do with each. `busy` rows (being sent now) are
/// skipped.
pub fn resume_plan(store: &Store, config: &NotaryConfig, busy: &[Id]) -> Vec<ResumeStep> {
    let Some(contract) = config.contract_address.as_deref() else {
        return vec![];
    };
    let now = crate::store::now();
    store
        .notarizations
        .iter()
        .filter(|n| n.network == config.network.id() && n.contract_address == contract)
        .filter(|n| !busy.contains(&n.id))
        .filter_map(|n| match (n.status, &n.tx_hash) {
            (NotarizationStatus::Submitted, Some(hash)) => {
                let expired =
                    chrono::NaiveDateTime::parse_from_str(&n.created_at, "%Y-%m-%dT%H:%M:%S")
                        .is_ok_and(|t| now - t > SUBMITTED_EXPIRY);
                Some(if expired {
                    ResumeStep::Resubmit {
                        id: n.id,
                        commitment: n.commitment,
                    }
                } else {
                    ResumeStep::Lookup {
                        id: n.id,
                        tx_hash: hash.clone(),
                        commitment: n.commitment,
                    }
                })
            }
            (NotarizationStatus::Pending | NotarizationStatus::Submitted, _) => {
                Some(ResumeStep::Resubmit {
                    id: n.id,
                    commitment: n.commitment,
                })
            }
            _ => None,
        })
        .collect()
}

/// Ask the indexer about a submitted transaction. `Ok(Some)`: in a block
/// and the commitment is in the contract's state; `Ok(None)`: not (yet)
/// there; `Err`: couldn't ask.
pub fn lookup(
    endpoint: &indexer::Endpoint,
    contract: &str,
    tx_hash: &str,
    commitment: &[u8; 32],
) -> anyhow::Result<Option<NotarizationTx>> {
    let claim = indexer::Claim {
        contract,
        tx_hash,
        commitment,
        block_height: None,
        block_time_ms: None,
    };
    Ok(match indexer::verify(endpoint, &claim)? {
        indexer::Verdict::Valid(on) => Some(NotarizationTx {
            tx_hash: Some(tx_hash.to_string()),
            block_height: i64::try_from(on.block_height).ok(),
            block_time_ms: Some(on.block_time_ms),
        }),
        indexer::Verdict::Invalid(_) => None,
    })
}

/// Record a lookup that found the transaction: `confirmed`.
pub fn record_lookup(store: &mut Store, id: Id, tx: &NotarizationTx) -> anyhow::Result<()> {
    store.update_notarization(id, NotarizationStatus::Confirmed, tx, None)
}

/// Put a failed row back to `pending`, to send it again.
pub fn reset_for_retry(store: &mut Store, id: Id) -> anyhow::Result<()> {
    store.update_notarization(
        id,
        NotarizationStatus::Pending,
        &NotarizationTx::default(),
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seed::{MemorySeedStore, Seed};
    use crate::store::NewItem;
    use std::sync::atomic::{AtomicUsize, Ordering};

    const CONTRACT: &str = "cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd";

    fn config() -> NotaryConfig {
        NotaryConfig {
            network: MidnightNetwork::Undeployed,
            endpoints: default_endpoints(MidnightNetwork::Undeployed, None).unwrap(),
            contract_address: Some(CONTRACT.into()),
            data_dir: std::env::temp_dir(),
            backend: Backend::Sidecar {
                node: "node".into(),
                main_js: PathBuf::from("main.js"),
            },
        }
    }

    /// A fake sidecar in shell speaking the protocol. `init` fails while the
    /// counter file holds fewer than `$FAIL_INITS` lines; `crash` exits;
    /// `notarize` sends `submitted` first. Every request line is appended to
    /// `requests` (so tests can check what was sent).
    #[cfg(unix)]
    fn fake_sidecar(fail_inits: usize) -> (CommandLauncher, PathBuf) {
        let script = crate::sidecar::tests::script(
            "notary",
            r#"dir=$(dirname "$0")
echo "fake sidecar ready" >&2
while IFS= read -r line; do
  printf '%s\n' "$line" >> "$dir/requests"
  id=$(printf '%s' "$line" | sed 's/.*"id":\([0-9]*\).*/\1/')
  ok() { echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":$1}"; }
  err() { echo "{\"jsonrpc\":\"2.0\",\"id\":$id,\"error\":{\"code\":$1,\"message\":\"$3\",\"data\":{\"code\":\"$2\"}}}"; }
  case "$line" in
    *'"init"'*)
      echo x >> "$dir/inits"
      if [ "$(wc -l < "$dir/inits")" -le "$FAIL_INITS" ]; then echo "init failed on purpose" >&2; exit 1; fi
      ok '{"network":"undeployed","address":"mn_addr_test1","contractAddress":null}' ;;
    *'"status"'*) ok '{"network":"undeployed","address":"mn_addr_test1","contractAddress":null,"synced":true,"proofServer":true,"balances":{"night":"1500000","dust":"0"},"unregisteredNightUtxos":1}' ;;
    *'"crash"'*) echo "crashing on purpose" >&2; exit 2 ;;
    *'"notarize"'*)
      c=$(printf '%s' "$line" | sed 's/.*"commitment":"\([0-9a-f]*\)".*/\1/')
      echo "{\"jsonrpc\":\"2.0\",\"method\":\"submitted\",\"params\":{\"commitment\":\"$c\",\"txHash\":\"00aa\",\"txId\":\"00bb\"}}"
      ok '{"txHash":"00aa","txId":"00bb","blockHeight":42,"blockTimeMs":1795000000000}' ;;
    *'"registerDust"'*) err -32012 NO_DUST "no DUST to pay the fee" ;;
    *'"shutdown"'*) ok '{"ok":true}'; exit 0 ;;
    *) err -32601 METHOD_NOT_FOUND "no method" ;;
  esac
done
"#,
        );
        let dir = script.parent().unwrap().to_path_buf();
        let wrapper = dir.join("run.sh");
        std::fs::write(
            &wrapper,
            format!("FAIL_INITS={fail_inits} exec sh '{}'\n", script.display()),
        )
        .unwrap();
        (
            CommandLauncher {
                program: "sh".into(),
                args: vec![wrapper.into_os_string()],
            },
            dir,
        )
    }

    fn fast_backoff() -> Backoff {
        Backoff {
            base: Duration::from_millis(100),
            max: Duration::from_millis(400),
        }
    }

    #[test]
    fn backoff_doubles_up_to_the_cap() {
        let b = Backoff::default();
        assert_eq!(b.delay(1), Duration::from_secs(2));
        assert_eq!(b.delay(2), Duration::from_secs(4));
        assert_eq!(b.delay(5), Duration::from_secs(32));
        assert_eq!(b.delay(50), Duration::from_secs(300));
        assert_eq!(b.delay(0), Duration::from_secs(2));
    }

    #[cfg(unix)]
    #[test]
    fn starts_on_demand_and_passes_the_seed_over_stdin_only() {
        let (launcher, dir) = fake_sidecar(0);
        let seeds = MemorySeedStore::default();
        seeds.save(&Seed::from_bytes([0x5a; 32])).unwrap();
        let notes = Arc::new(Mutex::new(Vec::new()));
        let n2 = notes.clone();
        let notary = SidecarNotary::new(
            config(),
            Box::new(launcher),
            Box::new(seeds),
            fast_backoff(),
            Arc::new(move |n| lock(&n2).push(n)),
        );
        assert_eq!(notary.phase(), Phase::Idle);
        assert!(
            !dir.join("requests").exists(),
            "nothing runs before the first call"
        );

        let status = notary.status().unwrap();
        assert_eq!(status.address, "mn_addr_test1");
        assert_eq!(status.night, Some(1_500_000));
        assert_eq!(
            status.not_ready_reason(true),
            Some("the wallet has no DUST yet")
        );
        assert!(
            matches!(notary.phase(), Phase::Ready(InitInfo { ref address, .. }) if address == "mn_addr_test1")
        );

        let outcome = notary.notarize(&[0xab; 32]).unwrap();
        assert_eq!(
            outcome,
            NotarizeOutcome::Recorded(NotarizationTx {
                tx_hash: Some("00aa".into()),
                block_height: Some(42),
                block_time_ms: Some(1_795_000_000_000),
            })
        );
        // The submitted notification reached the callback.
        let deadline = Instant::now() + Duration::from_secs(5);
        while lock(&notes).is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        let submitted = Submitted::from_notification(&lock(&notes)[0]).unwrap();
        assert_eq!(submitted.commitment, [0xab; 32]);
        assert_eq!(submitted.tx_hash, "00aa");

        let err = notary.register_dust().unwrap_err();
        assert_eq!(err.code(), "NO_DUST");
        assert!(err.to_string().contains("Register for DUST"), "{err}");

        notary.shutdown(Duration::from_secs(5));
        assert_eq!(notary.phase(), Phase::Stopped);
        assert_eq!(notary.status().unwrap_err(), NotaryError::Disabled);

        let requests = std::fs::read_to_string(dir.join("requests")).unwrap();
        let init = requests.lines().next().unwrap();
        assert!(init.contains(r#""method":"init""#), "{init}");
        assert!(init.contains(&"5a".repeat(32)), "the seed goes in init");
        assert!(init.contains(&format!(r#""contractAddress":"{CONTRACT}""#)));
        assert_eq!(
            requests.matches(&"5a".repeat(32)).count(),
            1,
            "the seed is sent once, in init only"
        );
        assert!(requests.lines().last().unwrap().contains("shutdown"));
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_start_backs_off_then_restarts() {
        let (launcher, dir) = fake_sidecar(2);
        let notary = SidecarNotary::new(
            config(),
            Box::new(launcher),
            Box::new(MemorySeedStore::default()),
            fast_backoff(),
            Arc::new(|_| {}),
        );
        // First start: the process exits during init.
        let err = notary.status().unwrap_err();
        assert_eq!(err.code(), "CRASHED", "{err:?}");
        assert!(err.to_string().contains("init failed on purpose"), "{err}");
        // Right away: backing off, no new process.
        let err = notary.status().unwrap_err();
        assert!(matches!(err, NotaryError::Backoff { .. }), "{err:?}");
        assert!(matches!(notary.phase(), Phase::Waiting { .. }));
        assert_eq!(
            std::fs::read_to_string(dir.join("inits"))
                .unwrap()
                .lines()
                .count(),
            1
        );
        // After the wait: the second attempt fails too, the wait doubles.
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(notary.status().unwrap_err().code(), "CRASHED");
        match notary.phase() {
            Phase::Waiting { retry_in, .. } => {
                assert!(retry_in > Duration::from_millis(100), "{retry_in:?}")
            }
            other => panic!("expected Waiting, got {other:?}"),
        }
        std::thread::sleep(Duration::from_millis(250));
        // Third attempt starts.
        assert_eq!(notary.status().unwrap().address, "mn_addr_test1");
        assert_eq!(
            std::fs::read_to_string(dir.join("inits"))
                .unwrap()
                .lines()
                .count(),
            3
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_crash_is_noticed_and_the_next_call_restarts_it() {
        let (launcher, dir) = fake_sidecar(0);
        let notary = SidecarNotary::new(
            config(),
            Box::new(launcher),
            Box::new(MemorySeedStore::default()),
            fast_backoff(),
            Arc::new(|_| {}),
        );
        notary.status().unwrap();
        let err = notary.call("crash", json!({})).unwrap_err();
        assert_eq!(err.code(), "CRASHED");
        assert!(err.to_string().contains("crashing on purpose"), "{err}");
        assert!(matches!(notary.phase(), Phase::Waiting { .. }));
        // Within the backoff: no restart yet.
        assert!(matches!(notary.status(), Err(NotaryError::Backoff { .. })));
        std::thread::sleep(Duration::from_millis(150));
        // After it: the next call starts a new sidecar.
        assert!(notary.status().is_ok());
        assert_eq!(
            std::fs::read_to_string(dir.join("inits"))
                .unwrap()
                .lines()
                .count(),
            2
        );
    }

    #[cfg(unix)]
    #[test]
    fn overlapping_first_calls_start_one_sidecar() {
        let (launcher, dir) = fake_sidecar(0);
        let notary = Arc::new(SidecarNotary::new(
            config(),
            Box::new(launcher),
            Box::new(MemorySeedStore::default()),
            fast_backoff(),
            Arc::new(|_| {}),
        ));
        let ok = Arc::new(AtomicUsize::new(0));
        let threads: Vec<_> = (0..4)
            .map(|_| {
                let (notary, ok) = (notary.clone(), ok.clone());
                std::thread::spawn(move || {
                    if notary.status().is_ok() {
                        ok.fetch_add(1, Ordering::SeqCst);
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        assert_eq!(ok.load(Ordering::SeqCst), 4);
        assert_eq!(
            std::fs::read_to_string(dir.join("inits"))
                .unwrap()
                .lines()
                .count(),
            1
        );
    }

    #[test]
    fn no_keyring_is_permanent_and_never_launches() {
        struct Never;
        impl Launch for Never {
            fn preflight(&self) -> Result<(), NotaryError> {
                Ok(())
            }
            fn launch(&self) -> Result<(Sidecar, Receiver<Notification>), NotaryError> {
                panic!("must not launch without a seed")
            }
        }
        let notary = SidecarNotary::new(
            config(),
            Box::new(Never),
            Box::new(MemorySeedStore::missing()),
            fast_backoff(),
            Arc::new(|_| {}),
        );
        let err = notary.status().unwrap_err();
        assert_eq!(err.code(), "NO_KEYRING");
        assert!(err.is_permanent());
        assert!(err.to_string().contains("Secret Service"), "{err}");
        assert!(matches!(notary.phase(), Phase::Failed(_)));
        // Still failed: not retried by itself.
        assert_eq!(notary.status().unwrap_err().code(), "NO_KEYRING");
    }

    #[test]
    fn errors_read_as_advice() {
        let rpc = |name: &str| {
            NotaryError::Rpc(RpcError {
                code: -1,
                name: name.into(),
                message: "detail".into(),
            })
        };
        assert!(rpc("NOT_SYNCED").to_string().contains("catching up"));
        assert!(rpc("NO_FUNDS").to_string().contains("Get test funds"));
        assert!(
            rpc("PROOF_SERVER_DOWN")
                .to_string()
                .contains(PROOF_SERVER_IMAGE)
        );
        assert!(rpc("PROOF_SERVER_DOWN").to_string().contains("rootless"));
        assert!(rpc("NO_CONTRACT").to_string().contains("Advanced"));
        assert!(rpc("INTERNAL").to_string().contains("detail"));
        assert!(!rpc("NOT_SYNCED").is_permanent());
        assert!(rpc("INVALID_PARAMS").is_permanent());
        let timeout = NotaryError::Timeout {
            method: "notarize".into(),
            after: Duration::from_secs(1200),
        };
        assert!(timeout.to_string().contains("downloading its parameters"));
        let backoff = NotaryError::Backoff {
            retry_in: Duration::from_secs(8),
            last: Box::new(rpc("NETWORK")),
        };
        assert_eq!(backoff.code(), "NETWORK");
        assert!(backoff.to_string().ends_with("(retrying in 8 s)"));
    }

    #[test]
    fn backend_choice() {
        let mut s = NotarizeSettings::default();
        assert_eq!(
            chosen_backend_with(&s, None).unwrap(),
            NotaryBackend::BUILT_IN
        );
        assert_eq!(
            chosen_backend_with(&s, Some("sidecar")).unwrap(),
            NotaryBackend::Sidecar
        );
        s.backend = Some(NotaryBackend::Sidecar);
        assert_eq!(
            chosen_backend_with(&s, Some(" ")).unwrap(),
            NotaryBackend::Sidecar
        );
        assert_eq!(
            chosen_backend_with(&s, Some("warp")).unwrap_err().code(),
            "CONFIG"
        );
        let native = chosen_backend_with(&s, Some("native"));
        if cfg!(feature = "native") {
            assert_eq!(native.unwrap(), NotaryBackend::Native);
            // The native backend needs no sidecar: a missing one is fine.
            s.backend = Some(NotaryBackend::Native);
            s.sidecar_path = Some("/nonexistent/main.js".into());
            let c = NotaryConfig::from_settings(&s, Path::new("/d")).unwrap();
            assert_eq!(c.backend, Backend::Native);
        } else {
            assert!(native.unwrap_err().to_string().contains("`native`"));
        }
    }

    #[test]
    fn native_errors_read_as_advice() {
        let e = |n: NativeError| NotaryError::Native(n);
        let no_dust = e(NativeError::NoDust {
            need: 400_000_000_000,
            balance: 0,
        });
        assert_eq!(no_dust.code(), "NO_DUST");
        assert!(no_dust.to_string().contains("enough DUST"), "{no_dust}");
        let nc = e(NativeError::NoContract(
            "the indexer knows no contract abab".into(),
        ));
        assert_eq!(nc.code(), "NO_CONTRACT");
        assert!(
            nc.to_string()
                .starts_with("No notary contract for this network")
        );
        let wrong = e(NativeError::WrongContract("verifier key differs".into()));
        assert!(wrong.to_string().contains("isn't the notary"), "{wrong}");
        assert!(
            e(NativeError::Network("down".into()))
                .to_string()
                .contains("Can't reach")
        );
        let params = e(NativeError::Params("Failed to fetch".into()));
        assert_eq!(params.code(), "PARAMS");
        assert!(
            params.to_string().contains("srs.midnight.network"),
            "{params}"
        );
        assert!(!params.is_permanent());
        let wait = e(NativeError::DustNotYet {
            need: 2 * 10u128.pow(14),
            available: 10u128.pow(14),
            wait_secs: 61,
        });
        assert_eq!(wait.code(), "DUST_NOT_YET");
        assert!(
            wait.to_string().contains("Try again in about 2 minutes."),
            "{wait}"
        );
        assert!(!wait.is_permanent());
        let none = e(NativeError::NoNight);
        assert_eq!(none.code(), "NO_FUNDS");
        assert!(none.to_string().contains("no tNIGHT"), "{none}");
        let small = e(NativeError::NightTooSmall { need: 2, cap: 1 });
        assert_eq!(small.code(), "NIGHT_TOO_SMALL");
        assert!(small.to_string().contains("Send more tNIGHT"), "{small}");
    }

    #[test]
    fn deploys_are_local_unless_asked() {
        assert!(deploy_refusal(MidnightNetwork::Undeployed, false).is_none());
        let why = deploy_refusal(MidnightNetwork::Preview, false).unwrap();
        assert_eq!(why.code(), "CONFIG");
        assert!(why.to_string().contains("--on-public-network"), "{why}");
        assert!(deploy_refusal(MidnightNetwork::Preprod, false).is_some());
        assert!(deploy_refusal(MidnightNetwork::Preview, true).is_none());
    }

    #[test]
    fn readiness_without_a_proof_server_or_night() {
        let mut s = WalletStatus {
            network: "undeployed".into(),
            address: "mn_addr_undeployed1x".into(),
            contract_address: None,
            synced: true,
            proof_server: None,
            night: None,
            dust: 1,
            unregistered_night_utxos: 0,
        };
        assert_eq!(s.not_ready_reason(true), None);
        // NIGHT tracked (B2): none, but DUST left still pays.
        s.night = Some(0);
        assert_eq!(s.not_ready_reason(true), None);
        s.dust = 0;
        assert_eq!(
            s.not_ready_reason(true),
            Some("the wallet has no tNIGHT yet")
        );
        s.night = Some(5);
        assert_eq!(s.not_ready_reason(true), Some("the wallet has no DUST yet"));
        s.proof_server = Some(false);
        assert_eq!(
            s.not_ready_reason(true),
            Some("the proof server isn't running")
        );
    }

    #[test]
    fn config_from_settings() {
        let dir = std::env::temp_dir().join(format!("metis-cfg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let main_js = dir.join("main.js");
        std::fs::write(&main_js, "").unwrap();
        let mut s = NotarizeSettings {
            backend: Some(NotaryBackend::Sidecar),
            sidecar_path: Some(main_js.to_string_lossy().into()),
            node_path: Some("/opt/node/bin/node".into()),
            ..Default::default()
        };
        let c = NotaryConfig::from_settings(&s, Path::new("/data")).unwrap();
        assert_eq!(c.network, MidnightNetwork::Preview);
        assert_eq!(c.endpoints.node_url, "wss://rpc.preview.midnight.network");
        assert_eq!(c.endpoints.proof_server_url, "http://127.0.0.1:6300");
        // Preview has a built-in shared notary.
        assert_eq!(c.contract_address.as_deref(), Some(PREVIEW_NOTARY));
        assert_eq!(c.data_dir, Path::new("/data/midnight/preview"));
        assert_eq!(
            c.backend,
            Backend::Sidecar {
                node: "/opt/node/bin/node".into(),
                main_js: main_js.clone()
            }
        );
        assert_eq!(c.init_params()["contractAddress"], PREVIEW_NOTARY);
        assert!(c.init_params().get("seed").is_none());

        s.network = MidnightNetwork::Undeployed;
        s.current_mut().node_url = Some("ws://127.0.0.1:19944".into());
        s.current_mut().indexer_url = Some(" http://127.0.0.1:18088/api/v4/graphql ".into());
        s.current_mut().contract_address = Some(format!("0x{}", CONTRACT.to_uppercase()));
        let c = NotaryConfig::from_settings(&s, Path::new("/data")).unwrap();
        assert_eq!(c.endpoints.node_url, "ws://127.0.0.1:19944");
        assert_eq!(
            c.endpoints.indexer_url,
            "http://127.0.0.1:18088/api/v4/graphql"
        );
        assert_eq!(c.contract_address.as_deref(), Some(CONTRACT));
        assert_eq!(c.init_params()["contractAddress"], CONTRACT);
        assert_eq!(c.init_params()["networkId"], "undeployed");

        s.current_mut().node_url = Some("http://wrong".into());
        assert_eq!(
            NotaryConfig::from_settings(&s, Path::new("/d"))
                .unwrap_err()
                .code(),
            "CONFIG"
        );
        s.current_mut().node_url = None;
        s.current_mut().contract_address = Some("not hex".into());
        assert!(NotaryConfig::from_settings(&s, Path::new("/d")).is_err());

        s.current_mut().contract_address = None;
        s.network = MidnightNetwork::Preprod;
        let err = NotaryConfig::from_settings(&s, Path::new("/d")).unwrap_err();
        assert!(err.to_string().contains("Blockfrost"), "{err}");
        s.blockfrost_token = Some("preprodABC123".into());
        let c = NotaryConfig::from_settings(&s, Path::new("/d")).unwrap();
        assert_eq!(c.contract_address, None);
        assert!(c.endpoints.indexer_url.contains("project_id=preprodABC123"));
        assert!(!format!("{}", c.indexer().unwrap()).contains("preprodABC123"));

        s.sidecar_path = Some(dir.join("missing.js").to_string_lossy().into());
        assert_eq!(
            NotaryConfig::from_settings(&s, Path::new("/d"))
                .unwrap_err()
                .code(),
            "SIDECAR_MISSING"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn missing_or_old_node_is_reported() {
        let err = check_node("/nonexistent/node-binary").unwrap_err();
        assert_eq!(err.code(), "NODE_MISSING");
        assert!(err.to_string().contains("Node.js 22"), "{err}");
    }

    #[test]
    fn amounts() {
        assert_eq!(format_amount(0, 6), "0");
        assert_eq!(format_amount(1_500_000, 6), "1.5");
        assert_eq!(format_amount(10_000_000_000, 6), "10,000");
        assert_eq!(format_amount(1_234_567_890_123, 6), "1,234,567.8901");
        assert_eq!(format_amount(191_827_852_011_339, 15), "0.1918");
        assert_eq!(format_amount(1, 15), "0");
    }

    fn store_with_task() -> (Store, Id) {
        let mut store = Store::open(rusqlite::Connection::open_in_memory().unwrap()).unwrap();
        let inbox = store.inbox_id();
        let id = store.add_item(NewItem::new(inbox, "Ship v1")).unwrap();
        (store, id)
    }

    #[test]
    fn records_follow_the_answers() {
        let (mut store, task) = store_with_task();
        let cfg = config();
        let p = prepare(&mut store, Target::Task(task), &cfg).unwrap();
        let row = |s: &Store| s.notarization(p.id).unwrap().clone();
        assert_eq!(row(&store).status, NotarizationStatus::Pending);
        assert_eq!(row(&store).network, "undeployed");
        assert_eq!(row(&store).contract_address, CONTRACT);

        // submitted → the hash is kept.
        let s = Submitted {
            commitment: p.commitment,
            tx_hash: "00aa".into(),
        };
        assert_eq!(record_submitted(&mut store, &s).unwrap(), Some(p.id));
        assert_eq!(row(&store).status, NotarizationStatus::Submitted);
        assert_eq!(row(&store).tx_hash.as_deref(), Some("00aa"));
        // An unknown commitment is ignored.
        let other = Submitted {
            commitment: [9; 32],
            tx_hash: "ff".into(),
        };
        assert_eq!(record_submitted(&mut store, &other).unwrap(), None);

        // A crash after submission keeps it submitted, to be looked up.
        let crashed: Result<NotarizeOutcome, NotaryError> =
            Err(NotaryError::Crashed(String::new()));
        assert_eq!(
            record_outcome(&mut store, p.id, &crashed).unwrap(),
            Recorded::AwaitingLookup
        );
        assert_eq!(row(&store).tx_hash.as_deref(), Some("00aa"));
        assert_eq!(
            resume_plan(&store, &cfg, &[]),
            vec![ResumeStep::Lookup {
                id: p.id,
                tx_hash: "00aa".into(),
                commitment: p.commitment
            }]
        );
        assert!(
            resume_plan(&store, &cfg, &[p.id]).is_empty(),
            "busy rows are skipped"
        );

        // The lookup confirms it.
        let tx = NotarizationTx {
            tx_hash: Some("00aa".into()),
            block_height: Some(7),
            block_time_ms: Some(1_795_000_000_000),
        };
        record_lookup(&mut store, p.id, &tx).unwrap();
        assert_eq!(row(&store).status, NotarizationStatus::Confirmed);
        assert_eq!(row(&store).block_height, Some(7));
        assert!(resume_plan(&store, &cfg, &[]).is_empty());
        // A late submitted notification doesn't undo a confirmation.
        record_submitted(&mut store, &s).unwrap();
        assert_eq!(row(&store).status, NotarizationStatus::Confirmed);
    }

    #[test]
    fn errors_before_submission_fail_the_row_and_retry_resubmits() {
        let (mut store, task) = store_with_task();
        let cfg = config();
        let p = prepare(&mut store, Target::Task(task), &cfg).unwrap();
        // Never handed over: a restart sends it again.
        assert_eq!(
            resume_plan(&store, &cfg, &[]),
            vec![ResumeStep::Resubmit {
                id: p.id,
                commitment: p.commitment
            }]
        );
        let no_dust: Result<NotarizeOutcome, NotaryError> = Err(NotaryError::Rpc(RpcError {
            code: -32012,
            name: "NO_DUST".into(),
            message: "no DUST".into(),
        }));
        let Recorded::Failed(why) = record_outcome(&mut store, p.id, &no_dust).unwrap() else {
            panic!("expected Failed");
        };
        assert!(why.contains("Register for DUST"));
        let n = store.notarization(p.id).unwrap();
        assert_eq!(n.status, NotarizationStatus::Failed);
        assert_eq!(n.error.as_deref(), Some(why.as_str()));
        assert!(
            resume_plan(&store, &cfg, &[]).is_empty(),
            "failed rows wait for the user"
        );

        reset_for_retry(&mut store, p.id).unwrap();
        assert_eq!(
            store.notarization(p.id).unwrap().status,
            NotarizationStatus::Pending
        );
        assert_eq!(store.notarization(p.id).unwrap().error, None);

        // Already on-chain without a known transaction: failed, explained.
        let already = Ok(NotarizeOutcome::AlreadyNotarized);
        let Recorded::Failed(why) = record_outcome(&mut store, p.id, &already).unwrap() else {
            panic!("expected Failed");
        };
        assert!(why.contains("didn't capture"));

        // Rows of other networks or contracts are left alone.
        let mut other = cfg.clone();
        other.contract_address = Some("ee".repeat(32));
        reset_for_retry(&mut store, p.id).unwrap();
        assert!(resume_plan(&store, &other, &[]).is_empty());
        other.contract_address = None;
        assert!(resume_plan(&store, &other, &[]).is_empty());
    }

    #[test]
    fn prepare_needs_a_contract() {
        let (mut store, task) = store_with_task();
        let mut cfg = config();
        cfg.contract_address = None;
        let err = prepare(&mut store, Target::Task(task), &cfg).unwrap_err();
        assert!(err.to_string().contains("notary contract"), "{err}");
        assert!(store.notarizations.is_empty(), "nothing stored");
    }

    #[test]
    fn lookups_against_a_fake_indexer() {
        use crate::indexer::tests::{
            CONTRACT as LIVE_CONTRACT, TX, fake_indexer, reply, state_with,
        };
        let (mut store, task) = store_with_task();
        let mut cfg = config();
        cfg.contract_address = Some(LIVE_CONTRACT.into());
        let p = prepare(&mut store, Target::Task(task), &cfg).unwrap();
        let state = state_with(p.commitment);
        let (url, _seen) = fake_indexer(200, reply(LIVE_CONTRACT, TX, &state, 1_795_000_000_000));
        let endpoint = indexer::Endpoint::custom(&url).unwrap();
        let found = lookup(&endpoint, LIVE_CONTRACT, TX, &p.commitment)
            .unwrap()
            .unwrap();
        assert_eq!(found.tx_hash.as_deref(), Some(TX));
        assert_eq!(found.block_height, Some(179_926));
        assert_eq!(found.block_time_ms, Some(1_795_000_000_000));
        record_lookup(&mut store, p.id, &found).unwrap();
        assert_eq!(
            store.notarization(p.id).unwrap().status,
            NotarizationStatus::Confirmed
        );
        // Not there (yet): None.
        let (url, _seen) = fake_indexer(200, r#"{"data":{"contractAction":null}}"#.to_string());
        let endpoint = indexer::Endpoint::custom(&url).unwrap();
        assert_eq!(
            lookup(&endpoint, LIVE_CONTRACT, TX, &p.commitment).unwrap(),
            None
        );
        // Indexer trouble: an error, not "missing".
        let (url, _seen) = fake_indexer(500, "down".to_string());
        let endpoint = indexer::Endpoint::custom(&url).unwrap();
        assert!(lookup(&endpoint, LIVE_CONTRACT, TX, &p.commitment).is_err());
    }
}
