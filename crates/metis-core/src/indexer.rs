//! Notarize phase N1: the on-chain half of `metis verify-proof`
//! (`docs/NOTARIZE.md` §4, §6).
//!
//! One GraphQL query to a Midnight indexer finds the proof's transaction and
//! the notary contract's state at the end of its block. The state is decoded
//! with Midnight's own crates and the commitment looked up in the
//! `commitments` set. Read-only: nothing is signed or sent on-chain.

use std::fmt;
use std::io::Cursor;
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use chrono::DateTime;
use midnight_base_crypto::fab::AlignedValue;
use midnight_onchain_state::state::{ContractState, StateValue};
use midnight_serialize::{GLOBAL_TAG, Tagged, peek_tag, tagged_deserialize};
use midnight_storage::db::InMemoryDB;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::notary::{from_hex, from_hex32};

/// Environment variable holding the Blockfrost project token for `preprod`.
pub const BLOCKFROST_TOKEN_VAR: &str = "METIS_BLOCKFROST_TOKEN";

const PREVIEW_URL: &str = "https://indexer.preview.midnight.network/api/v4/graphql";
const UNDEPLOYED_URL: &str = "http://localhost:8088/api/v4/graphql";
const PREPROD_URL: &str = "https://midnight-preprod.blockfrost.io/api/v0";

/// Whole request, connect included.
const TIMEOUT: Duration = Duration::from_secs(30);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// The response carries the contract's whole state, which grows with every
/// notarization. Far above today's size, low enough to stop a runaway reply.
const MAX_RESPONSE_BYTES: u64 = 64 * 1024 * 1024;

/// `Block.timestamp` is documented as a UNIX timestamp but the live indexer
/// returns milliseconds. Anything between these bounds is taken as
/// milliseconds; the same range in seconds is converted (in case the indexer
/// starts matching its docs). Fixed bounds, so a wrong local clock doesn't
/// matter.
const MIN_TIME_MS: i64 = 1_577_836_800_000; // 2020-01-01
const MAX_TIME_MS: i64 = 7_258_118_400_000; // 2200-01-01

/// The query, verified against the live Preview schema. `state` is the
/// contract state at the end of the action's block.
const QUERY: &str = "query MetisVerifyProof($address: HexEncoded!, $hash: HexEncoded!) { \
contractAction(address: $address, offset: {transactionOffset: {hash: $hash}}) { \
__typename address state transaction { hash block { height hash timestamp } } } }";

type Db = InMemoryDB;

// ----- endpoints -----------------------------------------------------------

/// Where to send the query. Its URL may hold a secret (the Blockfrost token),
/// so it's never printed: `Display` and `Debug` show the host (and port) only.
#[derive(Clone)]
pub struct Endpoint {
    url: String,
    host: String,
    secret: Option<String>,
}

impl Endpoint {
    /// The built-in indexer for a network name from a proof file.
    pub fn for_network(network: &str) -> Result<Self> {
        Self::for_network_with(network, std::env::var(BLOCKFROST_TOKEN_VAR).ok())
    }

    fn for_network_with(network: &str, blockfrost_token: Option<String>) -> Result<Self> {
        match network {
            "preview" => Self::custom(PREVIEW_URL),
            "undeployed" => Self::custom(UNDEPLOYED_URL),
            "preprod" => {
                let token = blockfrost_token.filter(|t| !t.trim().is_empty()).with_context(|| {
                    format!(
                        "preprod is queried through Blockfrost: set {BLOCKFROST_TOKEN_VAR} to your project token, \
                         or pass --indexer <url>"
                    )
                })?;
                let token = token.trim();
                // Goes into a query string unescaped; Blockfrost tokens are alphanumeric.
                if !token
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
                {
                    bail!(
                        "{BLOCKFROST_TOKEN_VAR} contains characters a Blockfrost token can't have"
                    );
                }
                let mut endpoint = Self::custom(PREPROD_URL)?;
                endpoint.url = format!("{PREPROD_URL}?project_id={token}");
                endpoint.secret = Some(token.to_string());
                Ok(endpoint)
            }
            other => bail!(
                "unknown network {other:?} (Metis knows preview, preprod and undeployed); \
                 pass --indexer <url> to check it anyway"
            ),
        }
    }

    /// An explicit GraphQL URL (`--indexer`).
    pub fn custom(url: &str) -> Result<Self> {
        let rest = url
            .strip_prefix("https://")
            .or_else(|| url.strip_prefix("http://"))
            .with_context(|| format!("indexer URL must start with http:// or https://: {url:?}"))?;
        let host = rest
            .split(['/', '?', '#'])
            .next()
            .unwrap_or_default()
            .rsplit('@')
            .next()
            .unwrap_or_default();
        if host.is_empty() {
            bail!("indexer URL has no host: {url:?}");
        }
        Ok(Self {
            url: url.to_string(),
            host: host.to_string(),
            secret: None,
        })
    }

    /// Treat the value of query parameter `key` (e.g. Blockfrost's
    /// `project_id`) as a secret: blanked out of error messages.
    pub fn with_secret_query(mut self, key: &str) -> Self {
        let needle = format!("{key}=");
        if let Some(at) = self.url.find(&needle) {
            let value: String = self.url[at + needle.len()..]
                .chars()
                .take_while(|c| *c != '&' && *c != '#')
                .collect();
            if !value.is_empty() {
                self.secret = Some(value);
            }
        }
        self
    }

    /// `text` with the secret, if any, blanked out.
    fn redact(&self, text: &str) -> String {
        match &self.secret {
            Some(secret) => text.replace(secret.as_str(), "***"),
            None => text.to_string(),
        }
    }
}

impl fmt::Display for Endpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.host)
    }
}

impl fmt::Debug for Endpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Endpoint")
            .field("host", &self.host)
            .finish_non_exhaustive()
    }
}

// ----- the query -----------------------------------------------------------

/// What the indexer says about one transaction's action on one contract.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContractAction {
    /// `ContractDeploy`, `ContractCall` or `ContractUpdate`.
    pub kind: String,
    pub address: String,
    /// Serialized contract state at the end of the action's block.
    pub state: Vec<u8>,
    pub tx_hash: String,
    pub block_height: u64,
    pub block_hash: String,
    /// Milliseconds since the UNIX epoch (normalised, see `MIN_TIME_MS`).
    pub block_time_ms: i64,
}

#[derive(Deserialize)]
struct GqlResponse {
    data: Option<GqlData>,
    #[serde(default)]
    errors: Option<Vec<GqlError>>,
}

#[derive(Deserialize)]
struct GqlError {
    message: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GqlData {
    contract_action: Option<GqlAction>,
}

#[derive(Deserialize)]
struct GqlAction {
    #[serde(rename = "__typename")]
    typename: String,
    address: String,
    state: String,
    transaction: GqlTransaction,
}

#[derive(Deserialize)]
struct GqlTransaction {
    hash: String,
    block: GqlBlock,
}

#[derive(Deserialize)]
struct GqlBlock {
    height: u64,
    hash: String,
    timestamp: i64,
}

/// The User-Agent is ureq's default (`ureq/<version>`), not `metis/<version>`:
/// on 2026-11-19 the Preview indexer's load balancer answered 403 to any
/// User-Agent containing "metis", in any case.
pub fn agent() -> ureq::Agent {
    // On Android the platform verifier needs the app's JNI context; the
    // bundled Mozilla roots do the job without it.
    let roots = if cfg!(target_os = "android") {
        ureq::tls::RootCerts::WebPki
    } else {
        ureq::tls::RootCerts::PlatformVerifier
    };
    let tls = ureq::tls::TlsConfig::builder().root_certs(roots).build();
    ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .http_status_as_error(false)
        .tls_config(tls)
        .build()
        .into()
}

/// Look up `tx_hash`'s action on contract `address`. `Ok(None)` means the
/// indexer has no such action: the transaction doesn't exist on this network
/// or didn't touch this contract. `Err` means the indexer couldn't be asked
/// or gave an answer Metis can't use.
pub fn contract_action(
    endpoint: &Endpoint,
    address: &str,
    tx_hash: &str,
) -> Result<Option<ContractAction>> {
    let body = json!({
        "query": QUERY,
        "variables": { "address": address, "hash": tx_hash },
    });
    let mut response = agent()
        .post(&endpoint.url)
        .header("Accept", "application/json")
        .send_json(&body)
        .map_err(|err| {
            anyhow!(
                "can't reach the indexer at {endpoint}: {}",
                endpoint.redact(&err.to_string())
            )
        })?;
    let status = response.status();
    let text = response
        .body_mut()
        .with_config()
        .limit(MAX_RESPONSE_BYTES)
        .read_to_string()
        .map_err(|err| {
            anyhow!(
                "reading the indexer's reply from {endpoint}: {}",
                endpoint.redact(&err.to_string())
            )
        })?;
    if !status.is_success() {
        bail!(
            "the indexer at {endpoint} answered HTTP {}{}",
            status.as_u16(),
            snippet(&endpoint.redact(&text))
        );
    }
    parse_response(&text).map_err(|err| {
        anyhow!(
            "indexer at {endpoint}: {}",
            endpoint.redact(&format!("{err:#}"))
        )
    })
}

/// The first line of a reply body, shortened, for an error message.
fn snippet(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or_default();
    if line.is_empty() {
        return String::new();
    }
    let short: String = line.chars().take(200).collect();
    let more = if short.len() < line.len() { "…" } else { "" };
    format!(": {short}{more}")
}

fn parse_response(text: &str) -> Result<Option<ContractAction>> {
    let raw: Value = serde_json::from_str(text)
        .map_err(|_| anyhow!("the reply is not JSON{}", snippet(text)))?;
    let reply: GqlResponse =
        serde_json::from_value(raw).context("the reply doesn't have the expected shape")?;
    if let Some(errors) = reply.errors.filter(|e| !e.is_empty()) {
        let messages: Vec<&str> = errors.iter().map(|e| e.message.as_str()).collect();
        bail!("query failed: {}", messages.join("; "));
    }
    let data = reply
        .data
        .context("the reply has neither data nor errors")?;
    let Some(action) = data.contract_action else {
        return Ok(None);
    };
    let state = from_hex(&action.state).context("contract state is not hex")?;
    Ok(Some(ContractAction {
        kind: action.typename,
        address: action.address,
        state,
        tx_hash: action.transaction.hash,
        block_height: action.transaction.block.height,
        block_hash: action.transaction.block.hash,
        block_time_ms: normalize_block_time(action.transaction.block.timestamp)?,
    }))
}

fn normalize_block_time(raw: i64) -> Result<i64> {
    if (MIN_TIME_MS..=MAX_TIME_MS).contains(&raw) {
        Ok(raw)
    } else if (MIN_TIME_MS / 1000..=MAX_TIME_MS / 1000).contains(&raw) {
        Ok(raw * 1000)
    } else {
        bail!("implausible block timestamp {raw}")
    }
}

// ----- contract state ------------------------------------------------------

/// Why a contract state couldn't answer the membership question.
#[derive(Debug)]
pub enum StateError {
    /// Not a contract state this version of Metis can read.
    Unsupported(String),
    /// A readable state, but not shaped like the notary contract's.
    NotNotary(String),
}

impl fmt::Display for StateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StateError::Unsupported(why) => {
                write!(
                    f,
                    "unsupported contract state format — update Metis ({why})"
                )
            }
            StateError::NotNotary(why) => write!(f, "not a Metis notary contract: {why}"),
        }
    }
}

impl std::error::Error for StateError {}

/// Is `commitment` in the notary contract's `commitments` set (ledger field
/// 0, a Compact `Set<Bytes<32>>`) in this serialized contract state?
///
/// Decoded with Midnight's crates: a byte search would be wrong, because keys
/// are stored with their trailing zero bytes stripped.
pub fn commitment_in_state(state: &[u8], commitment: &[u8; 32]) -> Result<bool, StateError> {
    let expected = <ContractState<Db> as Tagged>::tag();
    let tag = peek_tag(&mut Cursor::new(state))
        .map_err(|_| StateError::Unsupported(format!("no {GLOBAL_TAG} serialization tag")))?;
    if tag != expected {
        return Err(StateError::Unsupported(format!(
            "found {tag:?}, Metis reads {expected:?}"
        )));
    }
    let decoded: ContractState<Db> = tagged_deserialize(state)
        .map_err(|err| StateError::Unsupported(format!("can't decode it: {err}")))?;
    let StateValue::Array(fields) = decoded.data.get_ref() else {
        return Err(StateError::NotNotary(
            "its ledger is not a list of fields".into(),
        ));
    };
    let Some(StateValue::Map(set)) = fields.get(0) else {
        return Err(StateError::NotNotary(
            "its first ledger field is not a set".into(),
        ));
    };
    // The key encoding the compiled contract uses for a `Bytes<32>`.
    Ok(set.contains_key(&AlignedValue::from(*commitment)))
}

// ----- verification --------------------------------------------------------

/// The result of an on-chain check that got an answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The commitment existed no later than the end of this block.
    Valid(OnChain),
    /// The chain says no: why, in a sentence.
    Invalid(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OnChain {
    pub block_height: u64,
    pub block_time_ms: i64,
    /// Disagreements with what the proof file recorded (the indexer wins).
    pub warnings: Vec<String>,
}

/// What a proof claims about the chain.
#[derive(Clone, Copy, Debug)]
pub struct Claim<'a> {
    pub contract: &'a str,
    pub tx_hash: &'a str,
    pub commitment: &'a [u8; 32],
    pub block_height: Option<i64>,
    pub block_time_ms: Option<i64>,
}

/// Ask the indexer whether the claim holds. `Err` means it couldn't be
/// checked (network, indexer or format trouble), not that it's false.
pub fn verify(endpoint: &Endpoint, claim: &Claim<'_>) -> Result<Verdict> {
    if let Err(err) = from_hex32(claim.contract) {
        return Ok(Verdict::Invalid(format!(
            "bad contract address in the proof: {err:#}"
        )));
    }
    if let Err(err) = from_hex32(claim.tx_hash) {
        return Ok(Verdict::Invalid(format!(
            "bad transaction hash in the proof: {err:#}"
        )));
    }
    let Some(action) = contract_action(endpoint, claim.contract, claim.tx_hash)? else {
        return Ok(Verdict::Invalid(format!(
            "the indexer has no transaction {} acting on contract {}",
            claim.tx_hash, claim.contract
        )));
    };
    // The indexer answered about something else: don't trust the answer.
    if !action.address.eq_ignore_ascii_case(claim.contract) {
        bail!(
            "the indexer at {endpoint} answered for contract {} instead of {}",
            action.address,
            claim.contract
        );
    }
    if !action.tx_hash.eq_ignore_ascii_case(claim.tx_hash) {
        bail!(
            "the indexer at {endpoint} answered for transaction {} instead of {}",
            action.tx_hash,
            claim.tx_hash
        );
    }
    match commitment_in_state(&action.state, claim.commitment) {
        Ok(true) => {}
        Ok(false) => {
            return Ok(Verdict::Invalid(format!(
                "the commitment is not in contract {}'s state at the end of block {}",
                claim.contract, action.block_height
            )));
        }
        Err(err @ StateError::NotNotary(_)) => return Ok(Verdict::Invalid(err.to_string())),
        Err(err @ StateError::Unsupported(_)) => return Err(err.into()),
    }
    let mut warnings = Vec::new();
    if let Some(recorded) = claim.block_height
        && u64::try_from(recorded).ok() != Some(action.block_height)
    {
        warnings.push(format!(
            "the proof records block {recorded}, but the indexer puts the transaction in block {}; \
             the indexer's block is the one that counts",
            action.block_height
        ));
    }
    if let Some(recorded) = claim.block_time_ms
        && recorded != action.block_time_ms
    {
        warnings.push(format!(
            "the proof records block time {}, but the indexer says {}; the indexer's time is the one that counts",
            format_block_time(recorded),
            format_block_time(action.block_time_ms)
        ));
    }
    Ok(Verdict::Valid(OnChain {
        block_height: action.block_height,
        block_time_ms: action.block_time_ms,
        warnings,
    }))
}

/// `19 Nov 2026 14:02 UTC`.
pub fn format_block_time(ms: i64) -> String {
    DateTime::from_timestamp_millis(ms).map_or_else(
        || format!("{ms} ms"),
        |t| t.format("%-d %b %Y %H:%M UTC").to_string(),
    )
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::notary::to_hex;
    use midnight_onchain_state::state::ChargedState;
    use midnight_serialize::tagged_serialize;
    use std::io::{BufRead as _, BufReader, Read as _, Write as _};
    use std::net::TcpListener;
    use std::sync::mpsc;

    pub const KNOWN: &str = include_str!("fixtures/state_known.hex");
    const EDGE: &str = include_str!("fixtures/state_edge.hex");
    const LIVE: &str = include_str!("fixtures/state_live.hex");

    pub const CONTRACT: &str = "1616a3cf33ffc2c4678323150374b89a18807335bcbabd31621c56e0d3c0d203";
    pub const TX: &str = "16e2d4d03a163432566147bde6d7ea7252b36ab04d28b2d9e4f7a9251d36a33d";

    fn member(state_hex: &str, c: [u8; 32]) -> Result<bool, StateError> {
        commitment_in_state(&from_hex(state_hex.trim()).unwrap(), &c)
    }

    fn edge_key(last: u8) -> [u8; 32] {
        let mut c = [0x44; 32];
        c[31] = last;
        c
    }

    #[test]
    fn membership_in_known_states() {
        assert!(member(KNOWN, [0x11; 32]).unwrap());
        assert!(member(KNOWN, [0x22; 32]).unwrap());
        assert!(!member(KNOWN, [0x33; 32]).unwrap());
        assert!(!member(KNOWN, edge_key(0)).unwrap());
        // Trailing zero bytes are stripped in storage: still found, and not
        // confused with a neighbour.
        assert!(member(EDGE, edge_key(0)).unwrap());
        assert!(!member(EDGE, edge_key(1)).unwrap());
        assert!(member(EDGE, [0x11; 32]).unwrap());
    }

    #[test]
    fn live_state_decodes_but_is_not_a_notary() {
        let err = member(LIVE, [0x11; 32]).unwrap_err();
        assert!(matches!(err, StateError::NotNotary(_)), "{err}");
        assert_eq!(
            err.to_string(),
            "not a Metis notary contract: its first ledger field is not a set"
        );
    }

    #[test]
    fn unreadable_states_are_unsupported() {
        let unsupported = |bytes: &[u8]| match commitment_in_state(bytes, &[0x11; 32]) {
            Err(err @ StateError::Unsupported(_)) => err.to_string(),
            other => panic!("expected Unsupported, got {other:?}"),
        };
        let msg = unsupported(b"hello world");
        assert!(
            msg.starts_with("unsupported contract state format — update Metis"),
            "{msg}"
        );
        assert!(msg.contains("no midnight: serialization tag"), "{msg}");
        assert!(unsupported(b"").contains("no midnight:"));
        // A future version of the format.
        let mut v9 = from_hex(KNOWN.trim()).unwrap();
        let at = v9.windows(4).position(|w| w == b"[v8]").unwrap();
        v9[at + 2] = b'9';
        let msg = unsupported(&v9);
        assert!(msg.contains("found \"contract-state[v9]\""), "{msg}");
        // Right tag, damaged body.
        let mut cut = from_hex(KNOWN.trim()).unwrap();
        cut.truncate(cut.len() - 10);
        assert!(unsupported(&cut).contains("can't decode it"));
        let mut extra = from_hex(KNOWN.trim()).unwrap();
        extra.push(0);
        assert!(unsupported(&extra).contains("can't decode it"));
    }

    /// `state_known.hex` with `c` added to the set. Built with the same
    /// crates the check uses, so it only stands in for a real contract; the
    /// key encoding itself is covered by the Node-made fixtures above.
    pub fn state_with(c: [u8; 32]) -> String {
        let mut st: ContractState<Db> =
            tagged_deserialize(&from_hex(KNOWN.trim()).unwrap()[..]).unwrap();
        let StateValue::Array(fields) = st.data.get_ref() else {
            panic!("no fields")
        };
        let Some(StateValue::Map(set)) = fields.get(0) else {
            panic!("no set")
        };
        let set = set.insert(AlignedValue::from(c), StateValue::Null);
        let fields = fields.insert(0, StateValue::Map(set)).unwrap();
        st.data = ChargedState::new(StateValue::Array(fields));
        let mut out = Vec::new();
        tagged_serialize(&st, &mut out).unwrap();
        to_hex(&out)
    }

    #[test]
    fn built_state_contains_the_new_key() {
        let state = state_with([0x55; 32]);
        assert!(member(&state, [0x55; 32]).unwrap());
        assert!(member(&state, [0x11; 32]).unwrap());
        assert!(!member(&state, [0x33; 32]).unwrap());
    }

    #[test]
    fn block_time_is_milliseconds() {
        assert_eq!(
            normalize_block_time(1_795_059_852_000).unwrap(),
            1_795_059_852_000
        );
        // Seconds, as the schema documents, are converted.
        assert_eq!(
            normalize_block_time(1_795_059_852).unwrap(),
            1_795_059_852_000
        );
        assert!(normalize_block_time(0).is_err());
        assert!(normalize_block_time(-5).is_err());
        assert!(normalize_block_time(99_999_999_999_999).is_err());
        assert_eq!(
            format_block_time(1_795_059_852_000),
            "19 Nov 2026 03:44 UTC"
        );
    }

    #[test]
    fn endpoints() {
        let preview = Endpoint::for_network_with("preview", None).unwrap();
        assert_eq!(preview.to_string(), "indexer.preview.midnight.network");
        assert_eq!(preview.url, PREVIEW_URL);
        let local = Endpoint::for_network_with("undeployed", None).unwrap();
        assert_eq!(local.to_string(), "localhost:8088");
        let custom = Endpoint::custom("https://user:pw@example.org:8443/graphql?x=1").unwrap();
        assert_eq!(custom.to_string(), "example.org:8443");
        assert!(Endpoint::custom("ftp://example.org").is_err());
        assert!(Endpoint::custom("https:///graphql").is_err());
        let err = Endpoint::for_network_with("mainnet", None)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("unknown network \"mainnet\"") && err.contains("--indexer"),
            "{err}"
        );
    }

    #[test]
    fn preprod_needs_a_token_and_never_shows_it() {
        let err = Endpoint::for_network_with("preprod", None)
            .unwrap_err()
            .to_string();
        assert!(err.contains(BLOCKFROST_TOKEN_VAR), "{err}");
        assert!(Endpoint::for_network_with("preprod", Some("  ".into())).is_err());
        assert!(Endpoint::for_network_with("preprod", Some("a&b=c".into())).is_err());

        let token = "preprodSecret123";
        let ep = Endpoint::for_network_with("preprod", Some(token.into())).unwrap();
        assert_eq!(ep.url, format!("{PREPROD_URL}?project_id={token}"));
        assert_eq!(ep.to_string(), "midnight-preprod.blockfrost.io");
        assert!(!format!("{ep:?}").contains(token));
        assert_eq!(
            ep.redact(&format!("GET {}", ep.url)),
            format!("GET {PREPROD_URL}?project_id=***")
        );
    }

    // ----- a fake indexer ---------------------------------------------------

    /// What the fake server saw.
    pub struct Seen {
        pub request_line: String,
        pub headers: String,
        pub body: Value,
    }

    /// Serve one canned reply on 127.0.0.1. Returns the URL and the request.
    pub fn fake_indexer(status: u16, body: String) -> (String, mpsc::Receiver<Seen>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/api/v4/graphql", listener.local_addr().unwrap());
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request_line = String::new();
            reader.read_line(&mut request_line).unwrap();
            let mut headers = String::new();
            let mut length = 0;
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if line == "\r\n" || line.is_empty() {
                    break;
                }
                if let Some((name, value)) = line.split_once(':')
                    && name.eq_ignore_ascii_case("content-length")
                {
                    length = value.trim().parse().unwrap();
                }
                headers.push_str(&line);
            }
            let mut raw = vec![0; length];
            reader.read_exact(&mut raw).unwrap();
            let mut stream = stream;
            write!(
                stream,
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
            stream.flush().unwrap();
            let _ = tx.send(Seen {
                request_line,
                headers,
                body: serde_json::from_slice(&raw).unwrap_or(Value::Null),
            });
        });
        (url, rx)
    }

    /// A successful reply for `state_hex`.
    pub fn reply(address: &str, tx: &str, state_hex: &str, timestamp: i64) -> String {
        json!({"data": {"contractAction": {
            "__typename": "ContractCall",
            "address": address,
            "state": state_hex.trim(),
            "transaction": {"hash": tx, "block": {"height": 179_926, "hash": "ab".repeat(32), "timestamp": timestamp}},
        }}})
        .to_string()
    }

    fn lookup(status: u16, body: String) -> (Result<Option<ContractAction>>, Seen) {
        let (url, seen) = fake_indexer(status, body);
        let result = contract_action(&Endpoint::custom(&url).unwrap(), CONTRACT, TX);
        (result, seen.recv().unwrap())
    }

    #[test]
    fn lookup_success() {
        let (result, seen) = lookup(200, reply(CONTRACT, TX, KNOWN, 1_795_059_852_000));
        let action = result.unwrap().unwrap();
        assert_eq!(action.kind, "ContractCall");
        assert_eq!(action.address, CONTRACT);
        assert_eq!(action.tx_hash, TX);
        assert_eq!(action.block_height, 179_926);
        assert_eq!(action.block_time_ms, 1_795_059_852_000);
        assert_eq!(action.state, from_hex(KNOWN.trim()).unwrap());

        assert_eq!(seen.request_line.trim(), "POST /api/v4/graphql HTTP/1.1");
        // ureq's own User-Agent: Preview refuses anything containing "metis".
        let headers = seen.headers.to_ascii_lowercase();
        assert!(headers.contains("user-agent: ureq/"), "{headers}");
        assert!(!headers.contains("metis"), "{headers}");
        // Values go in variables, never into the query text.
        assert_eq!(seen.body["query"], QUERY);
        assert_eq!(
            seen.body["variables"],
            json!({"address": CONTRACT, "hash": TX})
        );
    }

    #[test]
    fn lookup_not_found() {
        let (result, _) = lookup(200, r#"{"data":{"contractAction":null}}"#.into());
        assert_eq!(result.unwrap(), None);
    }

    #[test]
    fn lookup_graphql_errors() {
        let body =
            r#"{"data":null,"errors":[{"message":"invalid address"},{"message":"also bad"}]}"#;
        let (result, _) = lookup(200, body.into());
        let err = format!("{:#}", result.unwrap_err());
        assert!(
            err.contains("query failed: invalid address; also bad"),
            "{err}"
        );
    }

    #[test]
    fn lookup_http_error() {
        let (result, _) = lookup(500, "Internal Server Error\nmore".into());
        let err = format!("{:#}", result.unwrap_err());
        assert!(
            err.contains("answered HTTP 500: Internal Server Error"),
            "{err}"
        );
    }

    #[test]
    fn lookup_bad_replies() {
        let (result, _) = lookup(200, "<html>oops</html>".into());
        assert!(
            format!("{:#}", result.unwrap_err())
                .contains("the reply is not JSON: <html>oops</html>")
        );
        let (result, _) = lookup(200, r#"{"data":{"contractAction":{"address":1}}}"#.into());
        assert!(format!("{:#}", result.unwrap_err()).contains("expected shape"));
        let (result, _) = lookup(200, reply(CONTRACT, TX, "zz", 1_795_059_852_000));
        assert!(format!("{:#}", result.unwrap_err()).contains("not hex"));
        let (result, _) = lookup(200, reply(CONTRACT, TX, KNOWN, 42));
        assert!(format!("{:#}", result.unwrap_err()).contains("implausible block timestamp 42"));
    }

    #[test]
    fn lookup_unreachable() {
        // Bind then drop: nothing listens on that port any more.
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let ep = Endpoint::custom(&format!("http://127.0.0.1:{port}/graphql")).unwrap();
        let err = format!("{:#}", contract_action(&ep, CONTRACT, TX).unwrap_err());
        assert!(
            err.starts_with(&format!("can't reach the indexer at 127.0.0.1:{port}")),
            "{err}"
        );
    }

    fn claim<'a>(c: &'a [u8; 32]) -> Claim<'a> {
        Claim {
            contract: CONTRACT,
            tx_hash: TX,
            commitment: c,
            block_height: None,
            block_time_ms: None,
        }
    }

    fn verify_with(body: String, claim: &Claim<'_>) -> Result<Verdict> {
        let (url, _seen) = fake_indexer(200, body);
        verify(&Endpoint::custom(&url).unwrap(), claim)
    }

    #[test]
    fn verify_member_and_not_member() {
        let ok = verify_with(
            reply(CONTRACT, TX, KNOWN, 1_795_059_852_000),
            &claim(&[0x22; 32]),
        )
        .unwrap();
        assert_eq!(
            ok,
            Verdict::Valid(OnChain {
                block_height: 179_926,
                block_time_ms: 1_795_059_852_000,
                warnings: vec![]
            })
        );
        // Upper-case hex from the indexer is the same address.
        let upper = reply(
            &CONTRACT.to_uppercase(),
            &TX.to_uppercase(),
            KNOWN,
            1_795_059_852_000,
        );
        assert!(matches!(
            verify_with(upper, &claim(&[0x22; 32])).unwrap(),
            Verdict::Valid(_)
        ));

        let no = verify_with(
            reply(CONTRACT, TX, KNOWN, 1_795_059_852_000),
            &claim(&[0x33; 32]),
        )
        .unwrap();
        let Verdict::Invalid(why) = no else {
            panic!("{no:?}")
        };
        assert!(
            why.contains("not in contract") && why.contains("block 179926"),
            "{why}"
        );

        let missing = verify_with(
            r#"{"data":{"contractAction":null}}"#.into(),
            &claim(&[0x22; 32]),
        )
        .unwrap();
        let Verdict::Invalid(why) = missing else {
            panic!("{missing:?}")
        };
        assert!(why.starts_with("the indexer has no transaction"), "{why}");

        let live = verify_with(
            reply(CONTRACT, TX, LIVE, 1_795_059_852_000),
            &claim(&[0x22; 32]),
        )
        .unwrap();
        assert!(
            matches!(live, Verdict::Invalid(ref why) if why.starts_with("not a Metis notary contract"))
        );
    }

    #[test]
    fn verify_refuses_an_answer_about_something_else() {
        let other = "99".repeat(32);
        let err = verify_with(
            reply(&other, TX, KNOWN, 1_795_059_852_000),
            &claim(&[0x22; 32]),
        )
        .unwrap_err();
        assert!(
            err.to_string()
                .contains(&format!("answered for contract {other}")),
            "{err}"
        );
        let err = verify_with(
            reply(CONTRACT, &other, KNOWN, 1_795_059_852_000),
            &claim(&[0x22; 32]),
        )
        .unwrap_err();
        assert!(
            err.to_string()
                .contains(&format!("answered for transaction {other}")),
            "{err}"
        );
        let mut v9 = KNOWN.trim().to_string();
        v9 = v9.replacen(&to_hex(b"[v8]"), &to_hex(b"[v9]"), 1);
        let err = verify_with(
            reply(CONTRACT, TX, &v9, 1_795_059_852_000),
            &claim(&[0x22; 32]),
        )
        .unwrap_err();
        assert!(
            err.to_string()
                .starts_with("unsupported contract state format — update Metis"),
            "{err}"
        );
    }

    #[test]
    fn verify_warns_when_the_proof_disagrees() {
        let c = [0x11; 32];
        let recorded = Claim {
            block_height: Some(179_000),
            block_time_ms: Some(1_795_000_000_000),
            ..claim(&c)
        };
        let Verdict::Valid(ok) =
            verify_with(reply(CONTRACT, TX, KNOWN, 1_795_059_852_000), &recorded).unwrap()
        else {
            panic!("not valid")
        };
        assert_eq!(ok.block_height, 179_926, "the indexer wins");
        assert_eq!(ok.warnings.len(), 2, "{:?}", ok.warnings);
        assert!(
            ok.warnings[0].contains("records block 179000")
                && ok.warnings[0].contains("block 179926")
        );
        assert!(ok.warnings[1].contains("19 Nov 2026 03:44 UTC"));
        let agreed = Claim {
            block_height: Some(179_926),
            block_time_ms: Some(1_795_059_852_000),
            ..claim(&c)
        };
        let Verdict::Valid(ok) =
            verify_with(reply(CONTRACT, TX, KNOWN, 1_795_059_852_000), &agreed).unwrap()
        else {
            panic!("not valid")
        };
        assert!(ok.warnings.is_empty());
    }

    #[test]
    fn verify_rejects_malformed_claims_without_asking() {
        // No server: these must not touch the network.
        let ep = Endpoint::custom("http://127.0.0.1:9/never").unwrap();
        let c = [0x11; 32];
        let bad = Claim {
            contract: "xyz",
            ..claim(&c)
        };
        assert!(
            matches!(verify(&ep, &bad).unwrap(), Verdict::Invalid(ref w) if w.starts_with("bad contract address"))
        );
        let bad = Claim {
            tx_hash: "abcd",
            ..claim(&c)
        };
        assert!(
            matches!(verify(&ep, &bad).unwrap(), Verdict::Invalid(ref w) if w.starts_with("bad transaction hash"))
        );
    }

    /// The real Preview indexer. Run with
    /// `METIS_LIVE_INDEXER=1 cargo test live_preview -- --ignored --nocapture`.
    #[test]
    #[ignore = "queries the live Preview indexer; set METIS_LIVE_INDEXER=1"]
    fn live_preview_lookup() {
        if std::env::var_os("METIS_LIVE_INDEXER").is_none() {
            eprintln!("METIS_LIVE_INDEXER not set; skipping");
            return;
        }
        let ep = Endpoint::for_network("preview").unwrap();
        let action = contract_action(&ep, CONTRACT, TX)
            .unwrap()
            .expect("known transaction not found");
        println!(
            "{} at block {} ({}, {} ms), state {} bytes",
            action.kind,
            action.block_height,
            format_block_time(action.block_time_ms),
            action.block_time_ms,
            action.state.len()
        );
        assert_eq!(action.kind, "ContractCall");
        assert!(action.address.eq_ignore_ascii_case(CONTRACT));
        assert!(action.tx_hash.eq_ignore_ascii_case(TX));
        assert_eq!(action.block_height, 179_926);
        // Milliseconds: 2026, not 1970 or year 58000.
        let year = DateTime::from_timestamp_millis(action.block_time_ms)
            .unwrap()
            .format("%Y")
            .to_string();
        assert_eq!(year, "2026");
        // The state decodes with the official crates (this contract isn't a notary).
        match commitment_in_state(&action.state, &[0x11; 32]) {
            Err(StateError::NotNotary(_)) | Ok(_) => {}
            Err(err) => panic!("{err}"),
        }
        assert!(
            contract_action(&ep, CONTRACT, &"00".repeat(32))
                .unwrap()
                .is_none()
        );
    }
}
