//! What option B reads from and sends to a Midnight network, without Node:
//! GraphQL queries to the indexer over HTTP, its `dustLedgerEvents` and
//! `unshieldedTransactions` subscriptions over WebSocket
//! (`graphql-transport-ws`), and the node's `author_submitExtrinsic` JSON-RPC.

use std::net::TcpStream;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow, bail};
use serde_json::{Value, json};
use tungstenite::client::IntoClientRequest as _;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

use super::Failure;
use crate::notary::{from_hex, to_hex};

/// The chain tip, as the indexer has it.
#[derive(Clone, Debug)]
pub struct Tip {
    pub height: u64,
    /// Milliseconds since the UNIX epoch.
    pub timestamp_ms: u64,
    /// Tagged `LedgerParameters` in force at this block.
    pub ledger_parameters: Vec<u8>,
}

/// A transaction the indexer has seen in a block.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Included {
    pub block_height: i64,
    pub block_time_ms: i64,
    /// `SUCCESS`, `PARTIAL_SUCCESS` or `FAILURE`.
    pub status: String,
    /// Fee paid, in SPECK, if the indexer reports it.
    pub fee: Option<String>,
}

/// A contract action as the indexer reports it.
#[derive(Clone, Debug)]
pub struct Action {
    pub tx_hash: String,
    pub block_height: i64,
    pub block_time_ms: i64,
    /// Tagged contract state at the end of the action's block.
    pub state: Vec<u8>,
}

pub struct Indexer {
    http: String,
    ws: String,
}

impl Indexer {
    /// `http` is the GraphQL endpoint (`…/api/v4/graphql`); the WebSocket one
    /// is the same URL with `ws(s)://` and `/ws` appended, as the indexer
    /// serves it.
    pub fn new(http: &str) -> Result<Self> {
        let http = http.trim_end_matches('/').to_string();
        let ws = if let Some(rest) = http.strip_prefix("http://") {
            format!("ws://{rest}/ws")
        } else if let Some(rest) = http.strip_prefix("https://") {
            format!("wss://{rest}/ws")
        } else {
            bail!("the indexer URL must start with http:// or https://");
        };
        Ok(Self { http, ws })
    }

    /// With its WebSocket URL given (Blockfrost's isn't `<http>/ws`).
    pub fn with_ws(http: &str, ws: &str) -> Self {
        Self {
            http: http.trim_end_matches('/').to_string(),
            ws: ws.to_string(),
        }
    }

    /// The HTTP URL without its query (which may hold a token).
    fn shown(&self) -> &str {
        self.http.split('?').next().unwrap_or_default()
    }

    fn query(&self, query: &str, variables: Value) -> Result<Value> {
        let body = json!({ "query": query, "variables": variables });
        let mut response = crate::indexer::agent()
            .post(&self.http)
            .header("Accept", "application/json")
            .send_json(&body)
            .map_err(|e| {
                anyhow!(Failure::Network(format!(
                    "can't reach the indexer at {}: {e}",
                    self.shown()
                )))
            })?;
        let status = response.status();
        let text = response
            .body_mut()
            .with_config()
            .limit(64 * 1024 * 1024)
            .read_to_string()
            .context("reading the indexer's reply")?;
        if !status.is_success() {
            bail!(Failure::Network(format!(
                "the indexer at {} answered HTTP {}",
                self.shown(),
                status.as_u16()
            )));
        }
        graphql_data(&text)
    }

    pub fn tip(&self) -> Result<Tip> {
        let data = self.query("{ block { height timestamp ledgerParameters } }", json!({}))?;
        let block = data.get("block").context("the indexer has no blocks yet")?;
        Ok(Tip {
            height: block
                .get("height")
                .and_then(Value::as_u64)
                .context("block height")?,
            timestamp_ms: block
                .get("timestamp")
                .and_then(Value::as_u64)
                .context("block timestamp")?,
            ledger_parameters: from_hex(
                block
                    .get("ledgerParameters")
                    .and_then(Value::as_str)
                    .context("ledger parameters")?,
            )
            .context("ledger parameters are not hex")?,
        })
    }

    /// The contract's current state (tagged `ContractState`), or `None` if the
    /// indexer knows no such contract.
    pub fn contract_state(&self, address: &str) -> Result<Option<Vec<u8>>> {
        let data = self.query(
            "query($a: HexEncoded!) { contractAction(address: $a) { state } }",
            json!({ "a": address }),
        )?;
        match data.get("contractAction") {
            None | Some(Value::Null) => Ok(None),
            Some(action) => {
                let state = action
                    .get("state")
                    .and_then(Value::as_str)
                    .context("contract state")?;
                Ok(Some(from_hex(state).context("contract state is not hex")?))
            }
        }
    }

    /// The contract's action in block `height`, if any: its transaction and
    /// the contract's state at the end of that block.
    pub fn contract_action_at(&self, address: &str, height: i64) -> Result<Option<Action>> {
        let data = self.query(
            "query($a: HexEncoded!, $h: Int!) { contractAction(address: $a, \
             offset: {blockOffset: {height: $h}}) { state transaction { hash block { height timestamp } } } }",
            json!({ "a": address, "h": height }),
        )?;
        let Some(action) = data.get("contractAction").filter(|a| !a.is_null()) else {
            return Ok(None);
        };
        Ok(Some(Action {
            tx_hash: action
                .pointer("/transaction/hash")
                .and_then(Value::as_str)
                .context("action transaction hash")?
                .to_string(),
            block_height: action
                .pointer("/transaction/block/height")
                .and_then(Value::as_i64)
                .context("action block height")?,
            block_time_ms: action
                .pointer("/transaction/block/timestamp")
                .and_then(Value::as_i64)
                .context("action block timestamp")?,
            state: from_hex(
                action
                    .get("state")
                    .and_then(Value::as_str)
                    .context("action state")?,
            )
            .context("action state is not hex")?,
        }))
    }

    /// The transaction with this hash, if the indexer has it in a block.
    pub fn transaction(&self, hash: &[u8; 32]) -> Result<Option<Included>> {
        let data = self.query(
            "query($h: HexEncoded!) { transactions(offset: {hash: $h}) { \
             __typename hash block { height timestamp } \
             ... on RegularTransaction { transactionResult { status } fee } } }",
            json!({ "h": to_hex(hash) }),
        )?;
        let Some(tx) = data
            .get("transactions")
            .and_then(Value::as_array)
            .and_then(|txs| txs.first())
        else {
            return Ok(None);
        };
        let block = tx.get("block").context("transaction without a block")?;
        Ok(Some(Included {
            block_height: block
                .get("height")
                .and_then(Value::as_i64)
                .context("block height")?,
            block_time_ms: block
                .get("timestamp")
                .and_then(Value::as_i64)
                .context("block timestamp")?,
            status: tx
                .pointer("/transactionResult/status")
                .and_then(Value::as_str)
                .unwrap_or("SUCCESS")
                .to_string(),
            fee: tx.get("fee").and_then(Value::as_str).map(str::to_string),
        }))
    }

    /// The DUST ledger events from id `from` on (included), in order:
    /// `(id, tagged event)`. The indexer keeps the subscription open after
    /// the last one; this stops at the `maxId` the events report, or after
    /// `idle` without a message.
    pub fn dust_events(&self, from: u64, idle: Duration) -> Result<Vec<(u64, Vec<u8>)>> {
        let mut ws = GraphqlWs::connect(&self.ws, idle)?;
        ws.subscribe(&format!(
            "subscription {{ dustLedgerEvents(id: {from}) {{ id raw maxId }} }}"
        ))?;
        let mut events = Vec::new();
        loop {
            let Some(payload) = ws.next()? else {
                // No message for `idle`: the chain has no (more) DUST events.
                break;
            };
            let event = payload
                .pointer("/data/dustLedgerEvents")
                .context("a dustLedgerEvents message without the event")?;
            let id = event
                .get("id")
                .and_then(Value::as_u64)
                .context("event id")?;
            let max = event
                .get("maxId")
                .and_then(Value::as_u64)
                .context("event maxId")?;
            let raw = from_hex(
                event
                    .get("raw")
                    .and_then(Value::as_str)
                    .context("event raw")?,
            )
            .context("event raw is not hex")?;
            events.push((id, raw));
            if id >= max {
                break;
            }
        }
        ws.close();
        Ok(events)
    }

    /// The `unshieldedTransactions` messages for `address` from transaction
    /// id `from` on (included; `None` from the start), in order. The first
    /// message is a progress note with the highest transaction id the
    /// indexer has for the address; this stops once that one arrived, or
    /// after `idle` without a message.
    pub fn unshielded_transactions(
        &self,
        address: &str,
        from: Option<u64>,
        idle: Duration,
    ) -> Result<Vec<Value>> {
        let mut ws = GraphqlWs::connect(&self.ws, idle)?;
        ws.subscribe_with(UNSHIELDED_TRANSACTIONS, json!({ "a": address, "t": from }))?;
        let mut messages = Vec::new();
        let mut highest: Option<u64> = None;
        let mut last: Option<u64> = None;
        loop {
            let Some(payload) = ws.next()? else { break };
            let event = payload
                .pointer("/data/unshieldedTransactions")
                .context("an unshieldedTransactions message without the event")?
                .clone();
            if let Some(h) = event.get("highestTransactionId").and_then(Value::as_u64) {
                highest = Some(highest.map_or(h, |old| old.max(h)));
            }
            if let Some(id) = event.pointer("/transaction/id").and_then(Value::as_u64) {
                last = Some(id);
                messages.push(event);
            }
            if unshielded_done(highest, last, from) {
                break;
            }
        }
        ws.close();
        Ok(messages)
    }
}

/// The unshielded transactions of an address, with what Metis needs of each
/// output (the same fields as the wallet SDK's subscription).
const UNSHIELDED_TRANSACTIONS: &str = "subscription($a: UnshieldedAddress!, $t: Int) { \
     unshieldedTransactions(address: $a, transactionId: $t) { __typename \
     ... on UnshieldedTransaction { transaction { id hash } \
     createdUtxos { owner tokenType value intentHash outputIndex ctime registeredForDustGeneration } \
     spentUtxos { owner tokenType value intentHash outputIndex ctime registeredForDustGeneration } } \
     ... on UnshieldedTransactionsProgress { highestTransactionId } } }";

/// Whether everything up to the indexer's highest transaction for the
/// address has arrived: `highest` from its progress note, `last` the last
/// transaction received, `from` where the subscription started.
fn unshielded_done(highest: Option<u64>, last: Option<u64>, from: Option<u64>) -> bool {
    match (highest, last) {
        (None, _) => false,
        // Nothing (new) for this address.
        (Some(h), None) => h == 0 || from.is_some_and(|f| h < f),
        (Some(h), Some(l)) => l >= h,
    }
}

/// `data` of a GraphQL reply, or its errors as one error.
fn graphql_data(text: &str) -> Result<Value> {
    let reply: Value = serde_json::from_str(text).context("the indexer's reply is not JSON")?;
    if let Some(errors) = reply.get("errors").and_then(Value::as_array)
        && !errors.is_empty()
    {
        let messages: Vec<&str> = errors
            .iter()
            .filter_map(|e| e.get("message").and_then(Value::as_str))
            .collect();
        bail!("indexer query failed: {}", messages.join("; "));
    }
    reply
        .get("data")
        .cloned()
        .context("the indexer's reply has neither data nor errors")
}

/// A minimal `graphql-transport-ws` client: one subscription at a time.
struct GraphqlWs {
    socket: WebSocket<MaybeTlsStream<TcpStream>>,
}

impl GraphqlWs {
    fn connect(url: &str, idle: Duration) -> Result<Self> {
        let mut request = url
            .into_client_request()
            .with_context(|| format!("indexer WebSocket URL {url}"))?;
        request.headers_mut().insert(
            "Sec-WebSocket-Protocol",
            "graphql-transport-ws"
                .parse()
                .context("WebSocket protocol header")?,
        );
        // tungstenite's wss:// needs a process-wide rustls provider (several
        // are compiled in). Fails harmlessly if one is installed already.
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
        let shown = url.split('?').next().unwrap_or_default().to_string();
        let (socket, _) = tungstenite::connect(request).map_err(|e| {
            anyhow!(Failure::Network(format!(
                "can't open the indexer WebSocket at {shown}: {e}"
            )))
        })?;
        let tcp = match socket.get_ref() {
            MaybeTlsStream::Plain(tcp) => tcp,
            MaybeTlsStream::Rustls(tls) => tls.get_ref(),
            _ => bail!("unsupported WebSocket stream for {shown}"),
        };
        tcp.set_read_timeout(Some(idle))
            .context("setting the WebSocket read timeout")?;
        let mut ws = Self { socket };
        ws.send(&json!({ "type": "connection_init" }))?;
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if Instant::now() > deadline {
                bail!("the indexer didn't acknowledge the WebSocket connection");
            }
            let Some(msg) = ws.read_json()? else { continue };
            match msg.get("type").and_then(Value::as_str) {
                Some("connection_ack") => return Ok(ws),
                Some("ping") => ws.send(&json!({ "type": "pong" }))?,
                other => bail!("unexpected WebSocket message before ack: {other:?}"),
            }
        }
    }

    fn send(&mut self, msg: &Value) -> Result<()> {
        self.socket
            .send(Message::text(msg.to_string()))
            .context("writing to the indexer WebSocket")
    }

    fn subscribe(&mut self, query: &str) -> Result<()> {
        self.send(&json!({ "id": "1", "type": "subscribe", "payload": { "query": query } }))
    }

    fn subscribe_with(&mut self, query: &str, variables: Value) -> Result<()> {
        self.send(&json!({
            "id": "1",
            "type": "subscribe",
            "payload": { "query": query, "variables": variables },
        }))
    }

    /// One JSON message, `None` on read timeout.
    fn read_json(&mut self) -> Result<Option<Value>> {
        match self.socket.read() {
            Ok(Message::Text(text)) => Ok(Some(
                serde_json::from_str(text.as_str()).context("a WebSocket message is not JSON")?,
            )),
            Ok(Message::Ping(data)) => {
                self.socket
                    .send(Message::Pong(data))
                    .context("answering a WebSocket ping")?;
                Ok(None)
            }
            Ok(Message::Close(_)) => bail!("the indexer closed the WebSocket"),
            Ok(_) => Ok(None),
            Err(tungstenite::Error::Io(e))
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                Err(anyhow!(Timeout))
            }
            Err(e) => Err(anyhow!(e).context("reading the indexer WebSocket")),
        }
    }

    /// The next subscription payload; `None` after the idle timeout.
    fn next(&mut self) -> Result<Option<Value>> {
        loop {
            let msg = match self.read_json() {
                Ok(Some(msg)) => msg,
                Ok(None) => continue,
                Err(e) if e.is::<Timeout>() => return Ok(None),
                Err(e) => return Err(e),
            };
            match msg.get("type").and_then(Value::as_str) {
                Some("next") => {
                    return Ok(Some(msg.get("payload").cloned().unwrap_or(Value::Null)));
                }
                Some("ping") => self.send(&json!({ "type": "pong" }))?,
                Some("error") => bail!(
                    "the indexer rejected the subscription: {}",
                    msg.get("payload").unwrap_or(&Value::Null)
                ),
                Some("complete") => return Ok(None),
                _ => {}
            }
        }
    }

    fn close(mut self) {
        let _ = self.send(&json!({ "id": "1", "type": "complete" }));
        let _ = self.socket.close(None);
    }
}

#[derive(Debug)]
struct Timeout;

impl std::fmt::Display for Timeout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("timed out")
    }
}

impl std::error::Error for Timeout {}

// ----- node ------------------------------------------------------------------

/// The pallet and call index of `Midnight::send_mn_transaction` in the node's
/// runtime (`midnight-node` `runtime/src/lib.rs`: pallet 5, call 0). Checked
/// against the devnet node's metadata with polkadot.js on 2026-11-19
/// (`api.tx.midnight.sendMnTransaction(…).method` = `0x0500…`).
const SEND_MN_TRANSACTION: [u8; 2] = [5, 0];
/// An unsigned (bare) extrinsic, format version 4.
const EXTRINSIC_V4_UNSIGNED: u8 = 0x04;

/// SCALE compact encoding of a length.
fn compact(n: usize, out: &mut Vec<u8>) {
    // Lengths here are far below 2^30; the 4-byte mode covers them.
    match n {
        0..=0x3f => out.push((n as u8) << 2),
        0x40..=0x3fff => out.extend_from_slice(&(((n as u16) << 2) | 0b01).to_le_bytes()),
        0x4000..=0x3fff_ffff => out.extend_from_slice(&(((n as u32) << 2) | 0b10).to_le_bytes()),
        _ => {
            let bytes = (n as u64).to_le_bytes();
            let used = 8 - (n as u64).leading_zeros() as usize / 8;
            out.push((((used - 4) as u8) << 2) | 0b11);
            out.extend_from_slice(&bytes[..used]);
        }
    }
}

/// The extrinsic carrying a serialized Midnight transaction.
pub fn extrinsic(midnight_tx: &[u8]) -> Vec<u8> {
    let mut body = vec![EXTRINSIC_V4_UNSIGNED];
    body.extend_from_slice(&SEND_MN_TRANSACTION);
    compact(midnight_tx.len(), &mut body);
    body.extend_from_slice(midnight_tx);
    let mut out = Vec::with_capacity(body.len() + 5);
    compact(body.len(), &mut out);
    out.extend_from_slice(&body);
    out
}

/// The runtime the extrinsic layout above was checked against: the spec
/// name, and the transaction version, which Substrate runtimes bump when
/// call indices or extrinsic formats change (devnet node 2.1.101 and
/// Preview on 2026-11-20: `midnight`, 4).
const SPEC_NAME: &str = "midnight";
const TRANSACTION_VERSION: u64 = 4;

/// The node's `state_getRuntimeVersion`: spec name, spec version and
/// transaction version.
pub fn runtime_version(node_url: &str) -> Result<(String, u64, u64)> {
    let v = rpc(node_url, "state_getRuntimeVersion", json!([]))?;
    let field = |k: &str| {
        v.get(k)
            .with_context(|| format!("runtime version without {k}"))
    };
    Ok((
        field("specName")?.as_str().context("specName")?.to_string(),
        field("specVersion")?.as_u64().context("specVersion")?,
        field("transactionVersion")?
            .as_u64()
            .context("transactionVersion")?,
    ))
}

/// Refuse a node whose runtime may lay out `send_mn_transaction`
/// differently from what Metis encodes by hand (pallet 5, call 0).
pub fn check_runtime(node_url: &str) -> Result<()> {
    let (name, spec, tx_version) = runtime_version(node_url)?;
    runtime_matches(&name, spec, tx_version)
}

fn runtime_matches(name: &str, spec: u64, tx_version: u64) -> Result<()> {
    if name != SPEC_NAME || tx_version != TRANSACTION_VERSION {
        bail!(Failure::NodeChanged(format!(
            "the node runs {name} {spec} with transaction version {tx_version}; this Metis \
             submits for {SPEC_NAME} with transaction version {TRANSACTION_VERSION}"
        )));
    }
    Ok(())
}

fn rpc(node_url: &str, method: &str, params: Value) -> Result<Value> {
    let url = node_url
        .replacen("ws://", "http://", 1)
        .replacen("wss://", "https://", 1);
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
    let mut response = crate::indexer::agent()
        .post(&url)
        .send_json(&body)
        .map_err(|e| {
            anyhow!(Failure::Network(format!(
                "can't reach the node at {url}: {e}"
            )))
        })?;
    let reply: Value = response
        .body_mut()
        .read_json()
        .context("the node's reply is not JSON")?;
    if let Some(err) = reply.get("error") {
        bail!("the node refused {method}: {err}");
    }
    reply
        .get("result")
        .cloned()
        .with_context(|| format!("the node's {method} reply has no result"))
}

/// Submit to the node over HTTP JSON-RPC. Returns the extrinsic hash.
pub fn submit(node_url: &str, midnight_tx: &[u8]) -> Result<String> {
    // Over the node's WebSocket, not HTTP: Preview's RPC proxy answers
    // HTTP 403 to request bodies above about 8 KB (seen 2026-11-20), and a
    // notarization or deploy is 5–8 KB of transaction, twice that in hex.
    let reply = rpc_ws(
        node_url,
        "author_submitExtrinsic",
        json!([format!("0x{}", to_hex(&extrinsic(midnight_tx)))]),
    )?;
    if let Some(err) = reply.get("error") {
        bail!(Failure::Rejected(err.to_string()));
    }
    reply
        .get("result")
        .and_then(Value::as_str)
        .map(str::to_string)
        .context("the node's reply has no result")
}

/// The node's WebSocket URL for `node_url` (`ws(s)://` as given, or the
/// `http(s)://` form turned into it).
fn ws_url(node_url: &str) -> String {
    node_url
        .replacen("http://", "ws://", 1)
        .replacen("https://", "wss://", 1)
}

/// One JSON-RPC call over the node's WebSocket; the whole reply (with its
/// `result` or `error`).
fn rpc_ws(node_url: &str, method: &str, params: Value) -> Result<Value> {
    let url = ws_url(node_url);
    // See `GraphqlWs::connect`: tungstenite's wss:// needs a process-wide
    // rustls provider.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let (mut socket, _) = tungstenite::connect(url.as_str()).map_err(|e| {
        anyhow!(Failure::Network(format!(
            "can't open the node's WebSocket at {url}: {e}"
        )))
    })?;
    let tcp = match socket.get_ref() {
        MaybeTlsStream::Plain(tcp) => tcp,
        MaybeTlsStream::Rustls(tls) => tls.get_ref(),
        _ => bail!("unsupported WebSocket stream for {url}"),
    };
    tcp.set_read_timeout(Some(Duration::from_secs(60)))
        .context("setting the WebSocket read timeout")?;
    let request = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
    socket
        .send(Message::text(request.to_string()))
        .context("writing to the node's WebSocket")?;
    let reply = loop {
        match socket.read() {
            Ok(Message::Text(text)) => {
                let v: Value = serde_json::from_str(text.as_str())
                    .context("the node's WebSocket reply is not JSON")?;
                if v.get("id").and_then(Value::as_u64) == Some(1) {
                    break v;
                }
            }
            Ok(Message::Ping(data)) => {
                let _ = socket.send(Message::Pong(data));
            }
            Ok(Message::Close(_)) => bail!(Failure::Network(format!(
                "the node closed its WebSocket at {url} before answering {method}"
            ))),
            Ok(_) => {}
            Err(e) => {
                return Err(anyhow!(Failure::Network(format!(
                    "no answer to {method} from the node at {url}: {e}"
                ))));
            }
        }
    };
    let _ = socket.close(None);
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_compact() {
        let enc = |n| {
            let mut v = Vec::new();
            compact(n, &mut v);
            v
        };
        // Vectors from the SCALE codec docs.
        assert_eq!(enc(0), [0x00]);
        assert_eq!(enc(1), [0x04]);
        assert_eq!(enc(42), [0xa8]);
        assert_eq!(enc(69), [0x15, 0x01]);
        assert_eq!(enc(65535), [0xfe, 0xff, 0x03, 0x00]);
        assert_eq!(enc(1 << 30), [0x03, 0x00, 0x00, 0x00, 0x40]);
    }

    /// The same bytes polkadot.js produced on the devnet for
    /// `api.tx.midnight.sendMnTransaction('0xdeadbeef')`: `0x2004050010deadbeef`.
    #[test]
    fn extrinsic_matches_polkadot_js() {
        assert_eq!(
            to_hex(&extrinsic(&[0xde, 0xad, 0xbe, 0xef])),
            "2004050010deadbeef"
        );
    }

    #[test]
    fn indexer_urls() {
        let i = Indexer::new("http://127.0.0.1:18088/api/v4/graphql").unwrap();
        assert_eq!(i.ws, "ws://127.0.0.1:18088/api/v4/graphql/ws");
        let i = Indexer::new("https://x.example/api/v4/graphql/").unwrap();
        assert_eq!(i.ws, "wss://x.example/api/v4/graphql/ws");
        assert!(Indexer::new("ftp://x").is_err());
    }

    /// Live, read-only: the tip over HTTPS and one DUST event over `wss://`
    /// from Preview's public indexer. `cargo test -- --ignored preview_wss`.
    #[test]
    #[ignore = "needs the internet"]
    fn preview_wss() {
        let indexer =
            Indexer::new("https://indexer.preview.midnight.network/api/v4/graphql").unwrap();
        let tip = indexer.tip().unwrap();
        assert!(tip.height > 0);
        let mut ws = GraphqlWs::connect(&indexer.ws, Duration::from_secs(20)).unwrap();
        ws.subscribe("subscription { dustLedgerEvents(id: 0) { id maxId } }")
            .unwrap();
        let first = ws.next().unwrap().expect("a DUST event");
        let event = first.pointer("/data/dustLedgerEvents").unwrap();
        assert!(
            event.get("maxId").and_then(Value::as_u64).unwrap() > 0,
            "{first}"
        );
        ws.close();
    }

    /// Seen on the devnet: progress first (the highest id for the address),
    /// then the transactions; a resume past the highest gets progress only.
    #[test]
    fn unshielded_stream_ends() {
        assert!(!unshielded_done(None, None, None));
        assert!(!unshielded_done(None, Some(5), None));
        assert!(unshielded_done(Some(0), None, None));
        assert!(!unshielded_done(Some(31), None, None));
        assert!(!unshielded_done(Some(31), Some(30), None));
        assert!(unshielded_done(Some(31), Some(31), None));
        assert!(unshielded_done(Some(31), None, Some(32)));
        assert!(!unshielded_done(Some(31), None, Some(31)));
    }

    #[test]
    fn node_ws_urls() {
        assert_eq!(
            ws_url("https://rpc.preview.midnight.network"),
            "wss://rpc.preview.midnight.network"
        );
        assert_eq!(ws_url("http://127.0.0.1:19944"), "ws://127.0.0.1:19944");
        assert_eq!(ws_url("wss://x"), "wss://x");
    }

    #[test]
    fn runtime_guard() {
        assert!(runtime_matches("midnight", 2_001_100, 4).is_ok());
        let e = runtime_matches("midnight", 3_000_000, 5).unwrap_err();
        assert!(matches!(
            e.downcast_ref::<Failure>(),
            Some(Failure::NodeChanged(_))
        ));
        assert!(runtime_matches("polkadot", 1, 4).is_err());
    }

    /// Live, read-only: Preview's node passes the guard over HTTPS.
    /// `cargo test -- --ignored preview_runtime`.
    #[test]
    #[ignore = "needs the internet"]
    fn preview_runtime() {
        check_runtime("wss://rpc.preview.midnight.network").unwrap();
    }

    #[test]
    fn graphql_errors() {
        assert_eq!(
            graphql_data(r#"{"data":{"a":1}}"#).unwrap(),
            json!({"a": 1})
        );
        let err = graphql_data(r#"{"errors":[{"message":"boom"}]}"#).unwrap_err();
        assert!(err.to_string().contains("boom"));
        assert!(graphql_data("nope").is_err());
    }
}
