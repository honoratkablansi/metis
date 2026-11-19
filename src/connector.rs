//! Notarize option D: through the user's browser wallet (Lace or any wallet
//! implementing the Midnight DApp Connector API 4.x), so Metis holds no seed
//! and runs no wallet or prover (`docs/NOTARIZE.md`, "Option D").
//!
//! Metis starts a short-lived HTTP server on `127.0.0.1` (random port), opens
//! the system browser at `http://127.0.0.1:<port>/notarize?token=…`, and waits.
//! The page (`midnight/connector`, built into `dist/`) asks the wallet to
//! prove, balance, pay for and submit the `notarize` call, and reports back:
//!
//! ```text
//! GET  /notarize            the page (the token is written into it)
//! GET  /notarize.js, *.wasm the page's script and WebAssembly (from dist/files.json)
//! GET  /session             what to notarize: network, contract, commitment, title
//! GET  /zk/<file>           the compiled notary contract's keys and ZKIR (built in)
//! POST /status              {phase, message}: progress, printed by the CLI
//! POST /submitting          {txHash, txId}: balanced, about to be submitted
//! POST /done                {txHash, txId, blockHeight, blockTimeMs?}: in a block
//! POST /failed              {code, message}: the page gave up
//! POST /closed              the page is being closed or reloaded
//! ```
//!
//! Every request needs the session's random token (query `token=` or header
//! `X-Metis-Token`) and `Host: 127.0.0.1:<port>`. POSTs also need
//! `Origin: http://127.0.0.1:<port>` and a JSON body, and cross-site fetches
//! (`Sec-Fetch-Site`) are refused, so other web pages and other local origins
//! can't drive the session. Nothing sends CORS headers. The server serves this
//! one session only and stops when Metis stops waiting.
//!
//! Metis never trusts the page's word that a transaction landed: it looks the
//! transaction up with the indexer (the N1 code) and checks that the
//! commitment is in the contract state before marking the row confirmed.

use std::collections::HashMap;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use serde_json::{Value, json};

use crate::indexer::{self, Endpoint, StateError};
use crate::notary::{from_hex, from_hex32, to_hex};

/// Environment variable naming the built page directory (`midnight/connector/dist`).
pub const PAGE_DIR_VAR: &str = "METIS_CONNECTOR_DIR";

/// The compiled notary contract, as the page's `FetchZkConfigProvider` asks
/// for it under `/zk/`. Built in, so the keys always match the contract the
/// page bundles (the page also pins the manifest's SHA-256).
const ZK_FILES: &[(&str, &[u8])] = &[
    (
        "compiler/contract-info.json",
        include_bytes!("../midnight/contract/managed/notary/compiler/contract-info.json"),
    ),
    (
        "compiler/contract-manifest.json",
        include_bytes!("../midnight/contract/managed/notary/compiler/contract-manifest.json"),
    ),
    (
        "keys/notarize.prover",
        include_bytes!("../midnight/contract/managed/notary/keys/notarize.prover"),
    ),
    (
        "keys/notarize.verifier",
        include_bytes!("../midnight/contract/managed/notary/keys/notarize.verifier"),
    ),
    (
        "zkir/notarize.bzkir",
        include_bytes!("../midnight/contract/managed/notary/zkir/notarize.bzkir"),
    ),
    (
        "zkir/notarize.zkir",
        include_bytes!("../midnight/contract/managed/notary/zkir/notarize.zkir"),
    ),
];

const TOKEN_PLACEHOLDER: &str = "__METIS_TOKEN__";
const MAX_HEADER_BYTES: usize = 16 * 1024;
const MAX_BODY_BYTES: usize = 64 * 1024;
const MAX_CONNECTIONS: usize = 32;
const IO_TIMEOUT: Duration = Duration::from_secs(10);

/// The page allows scripts and WebAssembly from itself only, and network
/// requests to Metis and to the indexer the wallet is configured with (any
/// URL: Metis can't know it in advance).
const CSP: &str = "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; \
connect-src 'self' http: https: ws: wss:; img-src 'self' data: https:; style-src 'unsafe-inline'; \
base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

// ----- the page files ------------------------------------------------------

/// The built page: `notarize.html`, `notarize.js` and the `.wasm` files
/// listed in `files.json`, read into memory.
pub struct PageFiles {
    html: String,
    files: HashMap<String, Arc<Vec<u8>>>,
}

impl PageFiles {
    /// Where the built page is: `explicit`, else `$METIS_CONNECTOR_DIR`, else
    /// `connector/` next to the executable, else the source tree's
    /// `midnight/connector/dist` (development builds).
    pub fn locate(explicit: Option<&Path>) -> PathBuf {
        if let Some(dir) = explicit {
            return dir.to_path_buf();
        }
        if let Some(dir) = std::env::var_os(PAGE_DIR_VAR) {
            return PathBuf::from(dir);
        }
        if let Some(dir) = std::env::current_exe()
            .ok()
            .and_then(|exe| Some(exe.parent()?.join("connector")))
            .filter(|dir| dir.join("files.json").is_file())
        {
            return dir;
        }
        Path::new(env!("CARGO_MANIFEST_DIR")).join("midnight/connector/dist")
    }

    pub fn load(dir: &Path) -> Result<Self> {
        let list = dir.join("files.json");
        let names: Vec<String> =
            serde_json::from_slice(&std::fs::read(&list).with_context(|| {
                format!(
                    "the notarize page isn't built ({} is missing): run `npm ci && npm run build` \
                 in midnight/connector, or set {PAGE_DIR_VAR}",
                    list.display()
                )
            })?)
            .with_context(|| format!("{} is not a list of file names", list.display()))?;
        let mut files = HashMap::new();
        let mut html = None;
        for name in names {
            if name.is_empty()
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                || name.starts_with('.')
            {
                bail!("{}: refusing file name {name:?}", list.display());
            }
            let bytes =
                std::fs::read(dir.join(&name)).with_context(|| format!("reading {name}"))?;
            if name == "notarize.html" {
                html = Some(String::from_utf8(bytes).context("notarize.html is not UTF-8")?);
            } else {
                files.insert(name, Arc::new(bytes));
            }
        }
        let html = html.context("files.json doesn't list notarize.html")?;
        if !html.contains(TOKEN_PLACEHOLDER) || !files.contains_key("notarize.js") {
            bail!("{} is not a Metis notarize page", dir.display());
        }
        Ok(Self { html, files })
    }
}

// ----- the session ---------------------------------------------------------

/// What the page is asked to notarize (`GET /session`).
#[derive(Clone, Debug)]
pub struct SessionInfo {
    pub network: String,
    pub contract: String,
    pub commitment: [u8; 32],
    pub title: String,
    /// `task` or `project`.
    pub kind: String,
    pub deadline_ms: i64,
}

/// What the page reported, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// The page loaded and fetched its session (again, after a reload).
    Opened,
    Status {
        phase: String,
        message: String,
    },
    /// Balanced and about to be submitted by the wallet.
    Submitting {
        tx_hash: String,
        tx_id: String,
    },
    /// The page saw the transaction in a block (per the wallet's indexer).
    Done {
        tx_hash: String,
        tx_id: String,
        block_height: i64,
        block_time_ms: Option<i64>,
    },
    Failed {
        code: String,
        message: String,
    },
    Closed,
}

#[derive(Default)]
struct State {
    finished: bool,
    submitted: Option<String>,
}

struct Shared {
    port: u16,
    token: String,
    host: String,
    origin: String,
    page: PageFiles,
    session_json: Vec<u8>,
    state: Mutex<State>,
    events: Mutex<Sender<Event>>,
}

/// A running session server. Dropping it stops it.
pub struct Server {
    shared: Arc<Shared>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    events: Receiver<Event>,
}

impl Server {
    /// Bind `127.0.0.1:0` and serve `page` for `session` with a fresh token.
    pub fn start(page: PageFiles, session: &SessionInfo) -> Result<Self> {
        let mut raw = [0u8; 32];
        getrandom::fill(&mut raw).context("the OS random generator is unavailable")?;
        Self::start_with_token(page, session, to_hex(&raw))
    }

    fn start_with_token(page: PageFiles, session: &SessionInfo, token: String) -> Result<Self> {
        let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))
            .context("can't listen on 127.0.0.1")?;
        let port = listener.local_addr()?.port();
        listener.set_nonblocking(true)?;
        let (tx, events) = mpsc::channel();
        let session_json = serde_json::to_vec(&json!({
            "networkId": session.network,
            "contractAddress": session.contract,
            "commitment": to_hex(&session.commitment),
            "circuitId": "notarize",
            "title": session.title,
            "kind": session.kind,
            "deadlineMs": session.deadline_ms,
        }))?;
        let shared = Arc::new(Shared {
            port,
            host: format!("127.0.0.1:{port}"),
            origin: format!("http://127.0.0.1:{port}"),
            token,
            page,
            session_json,
            state: Mutex::new(State::default()),
            events: Mutex::new(tx),
        });
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (shared, stop) = (shared.clone(), stop.clone());
            std::thread::Builder::new()
                .name("notarize-page".into())
                .spawn(move || accept_loop(&listener, &shared, &stop))?
        };
        Ok(Self {
            shared,
            stop,
            thread: Some(thread),
            events,
        })
    }

    /// The page's URL, token included. Treat it as a secret until the session ends.
    pub fn url(&self) -> String {
        format!(
            "http://127.0.0.1:{}/notarize?token={}",
            self.shared.port, self.shared.token
        )
    }

    #[cfg(test)]
    fn port(&self) -> u16 {
        self.shared.port
    }

    /// The next event, waiting at most `timeout`.
    pub fn next_event(&self, timeout: Duration) -> Option<Event> {
        self.events.recv_timeout(timeout).ok()
    }

    /// Stop answering (requests then get 410 Gone until the server stops).
    pub fn finish(&self) {
        lock(&self.shared.state).finished = true;
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.finish();
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn accept_loop(listener: &TcpListener, shared: &Arc<Shared>, stop: &AtomicBool) {
    let open = Arc::new(AtomicUsize::new(0));
    while !stop.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _)) => {
                if open.load(Ordering::SeqCst) >= MAX_CONNECTIONS {
                    drop(stream);
                    continue;
                }
                open.fetch_add(1, Ordering::SeqCst);
                let (shared, mine) = (shared.clone(), open.clone());
                let spawned = std::thread::Builder::new()
                    .name("notarize-page-conn".into())
                    .spawn(move || {
                        let _ = handle_connection(stream, &shared);
                        mine.fetch_sub(1, Ordering::SeqCst);
                    });
                if spawned.is_err() {
                    open.fetch_sub(1, Ordering::SeqCst);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

// ----- HTTP ----------------------------------------------------------------

struct Request {
    method: String,
    path: String,
    query: HashMap<String, String>,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

impl Request {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(String::as_str)
    }
}

struct Response {
    status: u16,
    content_type: &'static str,
    body: Arc<Vec<u8>>,
    html: bool,
}

impl Response {
    fn new(status: u16, content_type: &'static str, body: Vec<u8>) -> Self {
        Self {
            status,
            content_type,
            body: Arc::new(body),
            html: false,
        }
    }

    fn text(status: u16, text: &str) -> Self {
        Self::new(
            status,
            "text/plain; charset=utf-8",
            text.as_bytes().to_vec(),
        )
    }

    fn json(value: &Value) -> Self {
        Self::new(200, "application/json", value.to_string().into_bytes())
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        410 => "Gone",
        411 => "Length Required",
        413 => "Payload Too Large",
        415 => "Unsupported Media Type",
        421 => "Misdirected Request",
        431 => "Request Header Fields Too Large",
        _ => "Error",
    }
}

fn handle_connection(stream: TcpStream, shared: &Shared) -> std::io::Result<()> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(IO_TIMEOUT))?;
    stream.set_write_timeout(Some(Duration::from_secs(60)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let response = match read_request(&mut reader) {
        Ok(request) => route(&request, shared),
        Err(status) => Response::text(status, reason(status)),
    };
    write_response(stream, &response)
}

fn read_request(reader: &mut impl std::io::BufRead) -> Result<Request, u16> {
    let mut head = Vec::new();
    loop {
        let mut line = Vec::new();
        let n = reader
            .by_ref()
            .take((MAX_HEADER_BYTES + 1 - head.len()) as u64)
            .read_until(b'\n', &mut line)
            .map_err(|_| 400u16)?;
        if n == 0 {
            return Err(400);
        }
        head.extend_from_slice(&line);
        if head.len() > MAX_HEADER_BYTES {
            return Err(431);
        }
        if line == b"\r\n" || line == b"\n" {
            break;
        }
    }
    let head = String::from_utf8(head).map_err(|_| 400u16)?;
    let mut lines = head.lines();
    let mut parts = lines.next().unwrap_or_default().split(' ');
    let (Some(method), Some(target), Some(version)) = (parts.next(), parts.next(), parts.next())
    else {
        return Err(400);
    };
    if !version.starts_with("HTTP/1.") {
        return Err(400);
    }
    let mut headers = HashMap::new();
    for line in lines {
        if line.is_empty() {
            break;
        }
        let (name, value) = line.split_once(':').ok_or(400u16)?;
        let name = name.trim().to_ascii_lowercase();
        // A repeated security header is ambiguous: refuse it.
        if headers.insert(name, value.trim().to_string()).is_some() {
            return Err(400);
        }
    }
    if headers.contains_key("transfer-encoding") {
        return Err(411);
    }
    let length: usize = match headers.get("content-length") {
        Some(v) => v.parse().map_err(|_| 400u16)?,
        None => 0,
    };
    if length > MAX_BODY_BYTES {
        return Err(413);
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).map_err(|_| 400u16)?;
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let query = query
        .split('&')
        .filter_map(|kv| kv.split_once('='))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    Ok(Request {
        method: method.to_string(),
        path: path.to_string(),
        query,
        headers,
        body,
    })
}

fn write_response(mut stream: TcpStream, r: &Response) -> std::io::Result<()> {
    let mut head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nCache-Control: no-store\r\n\
         Referrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\n\
         Cross-Origin-Resource-Policy: same-origin\r\nConnection: close\r\n",
        r.status,
        reason(r.status),
        r.content_type,
        r.body.len()
    );
    if r.html {
        head.push_str(&format!(
            "Content-Security-Policy: {CSP}\r\nX-Frame-Options: DENY\r\n"
        ));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    stream.write_all(&r.body)?;
    stream.flush()
}

/// Equal-time comparison, so the token can't be guessed byte by byte.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

fn route(req: &Request, shared: &Shared) -> Response {
    // DNS rebinding: a page on another name resolving to 127.0.0.1 sends its own Host.
    if req.header("host") != Some(shared.host.as_str()) {
        return Response::text(421, "wrong Host");
    }
    // Other sites, and other ports on 127.0.0.1 (same-site), are refused.
    if let Some(site) = req.header("sec-fetch-site")
        && site != "same-origin"
        && site != "none"
    {
        return Response::text(403, "cross-site request refused");
    }
    let token = req
        .header("x-metis-token")
        .or_else(|| req.query.get("token").map(String::as_str))
        .unwrap_or_default();
    if !same(token, &shared.token) {
        return Response::text(403, "bad or missing token");
    }
    if lock(&shared.state).finished {
        return Response::text(
            410,
            "this notarization session is over; start Notarize again from Metis",
        );
    }
    match req.method.as_str() {
        "GET" => get(req, shared),
        "POST" => post(req, shared),
        _ => Response::text(405, "method not allowed"),
    }
}

fn get(req: &Request, shared: &Shared) -> Response {
    let path = req.path.as_str();
    if path == "/notarize" {
        let html = shared.page.html.replace(TOKEN_PLACEHOLDER, &shared.token);
        let mut r = Response::new(200, "text/html; charset=utf-8", html.into_bytes());
        r.html = true;
        return r;
    }
    if path == "/session" {
        emit(shared, Event::Opened);
        return Response::new(200, "application/json", shared.session_json.clone());
    }
    if let Some(file) = path.strip_prefix("/zk/") {
        return match ZK_FILES.iter().find(|(name, _)| *name == file) {
            Some((name, bytes)) => {
                let ct = if name.ends_with(".json") {
                    "application/json"
                } else {
                    "application/octet-stream"
                };
                Response::new(200, ct, bytes.to_vec())
            }
            None => Response::text(404, "not found"),
        };
    }
    if let Some(name) = path.strip_prefix('/')
        && let Some(bytes) = shared.page.files.get(name)
    {
        let ct = if name.ends_with(".js") {
            "text/javascript; charset=utf-8"
        } else if name.ends_with(".wasm") {
            "application/wasm"
        } else {
            "application/octet-stream"
        };
        return Response {
            status: 200,
            content_type: ct,
            body: bytes.clone(),
            html: false,
        };
    }
    Response::text(404, "not found")
}

fn emit(shared: &Shared, event: Event) {
    let _ = lock(&shared.events).send(event);
}

fn post(req: &Request, shared: &Shared) -> Response {
    if req.header("origin") != Some(shared.origin.as_str()) {
        return Response::text(403, "wrong or missing Origin");
    }
    let json_body = req
        .header("content-type")
        .is_some_and(|ct| ct.split(';').next().unwrap_or("").trim() == "application/json");
    if !json_body {
        return Response::text(415, "expected application/json");
    }
    let Ok(body) = serde_json::from_slice::<Value>(&req.body) else {
        return Response::text(400, "body is not JSON");
    };
    let text = |key: &str, max: usize| -> Option<String> {
        let s = body.get(key)?.as_str()?;
        Some(s.chars().filter(|c| !c.is_control()).take(max).collect())
    };
    match req.path.as_str() {
        "/status" => {
            let (Some(phase), Some(message)) = (text("phase", 40), text("message", 500)) else {
                return Response::text(400, "expected {phase, message}");
            };
            emit(shared, Event::Status { phase, message });
            Response::json(&json!({"ok": true}))
        }
        "/submitting" => {
            let (Some(tx_hash), Some(tx_id)) =
                (hash_field(&body, "txHash"), hex_field(&body, "txId"))
            else {
                return Response::text(400, "expected {txHash: 32-byte hex, txId: hex}");
            };
            {
                let mut state = lock(&shared.state);
                match &state.submitted {
                    Some(known) if *known != tx_hash => {
                        return Response::text(409, "another transaction was already submitted");
                    }
                    _ => state.submitted = Some(tx_hash.clone()),
                }
            }
            emit(shared, Event::Submitting { tx_hash, tx_id });
            Response::json(&json!({"ok": true}))
        }
        "/done" => {
            let (Some(tx_hash), Some(tx_id)) =
                (hash_field(&body, "txHash"), hex_field(&body, "txId"))
            else {
                return Response::text(400, "expected {txHash, txId, blockHeight}");
            };
            let Some(block_height) = body.get("blockHeight").and_then(Value::as_i64) else {
                return Response::text(400, "expected {txHash, txId, blockHeight}");
            };
            let block_time_ms = body.get("blockTimeMs").and_then(Value::as_i64);
            lock(&shared.state).finished = true;
            emit(
                shared,
                Event::Done {
                    tx_hash,
                    tx_id,
                    block_height,
                    block_time_ms,
                },
            );
            Response::json(&json!({"ok": true}))
        }
        "/failed" => {
            let (Some(code), Some(message)) = (text("code", 40), text("message", 1000)) else {
                return Response::text(400, "expected {code, message}");
            };
            lock(&shared.state).finished = true;
            emit(shared, Event::Failed { code, message });
            Response::json(&json!({"ok": true}))
        }
        "/closed" => {
            emit(shared, Event::Closed);
            Response::json(&json!({"ok": true}))
        }
        _ => Response::text(404, "not found"),
    }
}

/// A 32-byte hex field (a transaction hash), lower-cased.
fn hash_field(body: &Value, key: &str) -> Option<String> {
    let s = body.get(key)?.as_str()?;
    from_hex32(s).ok()?;
    Some(s.trim_start_matches("0x").to_ascii_lowercase())
}

/// A hex field of at most 256 bytes (a transaction identifier), lower-cased.
fn hex_field(body: &Value, key: &str) -> Option<String> {
    let s = body.get(key)?.as_str()?;
    let bytes = from_hex(s).ok()?;
    (!bytes.is_empty() && bytes.len() <= 256)
        .then(|| s.trim_start_matches("0x").to_ascii_lowercase())
}

// ----- opening the browser -------------------------------------------------

/// Open `url` in the user's default browser, with the OS's own opener
/// (`xdg-open`, `open`, or `rundll32 url.dll` on Windows). Doesn't wait for
/// the browser.
pub fn open_browser(url: &str) -> Result<()> {
    use std::process::{Command, Stdio};
    let mut cmd = if cfg!(target_os = "macos") {
        let mut c = Command::new("open");
        c.arg(url);
        c
    } else if cfg!(windows) {
        // Not `cmd /c start`: cmd would interpret characters in the URL.
        let mut c = Command::new("rundll32");
        c.args(["url.dll,FileProtocolHandler", url]);
        c
    } else {
        let mut c = Command::new("xdg-open");
        c.arg(url);
        c
    };
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("couldn't start the system's URL opener")?;
    // Reap it in the background; xdg-open usually exits at once.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

// ----- confirmation through the indexer ------------------------------------

/// What the indexer says about the notarization transaction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Confirmation {
    /// In block `block_height`, and the commitment is in the contract state.
    Confirmed {
        tx_hash: String,
        block_height: i64,
        block_time_ms: i64,
    },
    /// The chain says no (with why).
    Rejected(String),
    /// Not seen before the deadline (with the last error, if any).
    NotYet(Option<String>),
}

/// Ask the indexer, every `every`, until `deadline`, whether `tx_hash` acted
/// on `contract` and left `commitment` in its state.
pub fn confirm(
    endpoint: &Endpoint,
    contract: &str,
    tx_hash: &str,
    commitment: &[u8; 32],
    deadline: Instant,
    every: Duration,
) -> Confirmation {
    let mut last_error = None;
    loop {
        match indexer::contract_action(endpoint, contract, tx_hash) {
            Ok(Some(action)) => {
                if !action.address.eq_ignore_ascii_case(contract)
                    || !action.tx_hash.eq_ignore_ascii_case(tx_hash)
                {
                    return Confirmation::Rejected(format!(
                        "the indexer answered about contract {} / transaction {} instead",
                        action.address, action.tx_hash
                    ));
                }
                return match indexer::commitment_in_state(&action.state, commitment) {
                    Ok(true) => Confirmation::Confirmed {
                        tx_hash: action.tx_hash.to_ascii_lowercase(),
                        block_height: i64::try_from(action.block_height).unwrap_or(i64::MAX),
                        block_time_ms: action.block_time_ms,
                    },
                    Ok(false) => Confirmation::Rejected(format!(
                        "transaction {tx_hash} is in block {}, but the commitment is not in the contract state",
                        action.block_height
                    )),
                    Err(e @ (StateError::NotNotary(_) | StateError::Unsupported(_))) => {
                        Confirmation::Rejected(e.to_string())
                    }
                };
            }
            Ok(None) => {}
            Err(e) => last_error = Some(format!("{e:#}")),
        }
        if Instant::now() + every > deadline {
            return Confirmation::NotYet(last_error);
        }
        std::thread::sleep(every);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::indexer::tests::{CONTRACT, TX, fake_indexer, reply, state_with};

    const TOKEN: &str = "ab12";

    fn page_dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "metis-connector-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("notarize.html"),
            "<script src=\"/notarize.js?token=__METIS_TOKEN__\"></script>",
        )
        .unwrap();
        std::fs::write(dir.join("notarize.js"), "console.log(1)").unwrap();
        std::fs::write(dir.join("x.abc.wasm"), b"\0asm").unwrap();
        std::fs::write(
            dir.join("files.json"),
            r#"["notarize.html","notarize.js","x.abc.wasm"]"#,
        )
        .unwrap();
        dir
    }

    fn session() -> SessionInfo {
        SessionInfo {
            network: "undeployed".into(),
            contract: "cd".repeat(32),
            commitment: [7; 32],
            title: "Ship v1".into(),
            kind: "task".into(),
            deadline_ms: 1,
        }
    }

    fn server() -> Server {
        let page = PageFiles::load(&page_dir()).unwrap();
        Server::start_with_token(page, &session(), TOKEN.into()).unwrap()
    }

    /// Send a raw request; returns (status, body).
    fn send(port: u16, raw: &str) -> (u16, String) {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.write_all(raw.as_bytes()).unwrap();
        let mut raw = Vec::new();
        s.read_to_end(&mut raw).unwrap();
        let out = String::from_utf8_lossy(&raw);
        let status = out[9..12].parse().unwrap();
        let body = out
            .split_once("\r\n\r\n")
            .map(|(_, b)| b.to_string())
            .unwrap();
        (status, body)
    }

    fn get(port: u16, path: &str, extra: &str) -> (u16, String) {
        send(
            port,
            &format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{extra}\r\n"),
        )
    }

    fn post(port: u16, path: &str, body: &str, origin: Option<&str>) -> (u16, String) {
        let origin = origin.map_or_else(|| format!("http://127.0.0.1:{port}"), String::from);
        send(
            port,
            &format!(
                "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: {origin}\r\n\
                 X-Metis-Token: {TOKEN}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            ),
        )
    }

    #[test]
    fn serves_the_page_with_the_token() {
        let s = server();
        let p = s.port();
        assert!(s.url().ends_with(&format!(":{p}/notarize?token={TOKEN}")));
        let (status, body) = get(p, &format!("/notarize?token={TOKEN}"), "");
        assert_eq!(status, 200);
        assert_eq!(
            body,
            format!("<script src=\"/notarize.js?token={TOKEN}\"></script>")
        );
        assert_eq!(get(p, "/notarize.js?token=ab12", "").1, "console.log(1)");
        assert_eq!(get(p, "/x.abc.wasm", "X-Metis-Token: ab12\r\n").0, 200);
        let (status, body) = get(p, "/session", "X-Metis-Token: ab12\r\n");
        assert_eq!(status, 200);
        let v: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["networkId"], "undeployed");
        assert_eq!(v["commitment"], "07".repeat(32));
        assert_eq!(v["title"], "Ship v1");
        assert_eq!(s.next_event(Duration::from_secs(1)), Some(Event::Opened));
        let (status, body) = get(p, "/zk/keys/notarize.verifier", "X-Metis-Token: ab12\r\n");
        assert_eq!(status, 200);
        assert!(!body.is_empty());
        assert_eq!(
            get(p, "/zk/../../etc/passwd", "X-Metis-Token: ab12\r\n").0,
            404
        );
        assert_eq!(get(p, "/files.json", "X-Metis-Token: ab12\r\n").0, 404);
    }

    #[test]
    fn refuses_bad_tokens_hosts_origins_and_cross_site() {
        let s = server();
        let p = s.port();
        assert_eq!(get(p, "/notarize", "").0, 403);
        assert_eq!(get(p, "/notarize?token=ab13", "").0, 403);
        assert_eq!(get(p, "/notarize?token=ab1", "").0, 403);
        assert_eq!(get(p, "/session", "X-Metis-Token: AB12\r\n").0, 403);
        // DNS rebinding: right token, wrong Host.
        let (status, _) = send(
            p,
            &format!("GET /notarize?token={TOKEN} HTTP/1.1\r\nHost: evil.example:{p}\r\n\r\n"),
        );
        assert_eq!(status, 421);
        assert_eq!(
            get(p, "/session?token=ab12", "Sec-Fetch-Site: cross-site\r\n").0,
            403
        );
        assert_eq!(
            get(p, "/session?token=ab12", "Sec-Fetch-Site: same-site\r\n").0,
            403
        );
        assert_eq!(
            post(
                p,
                "/status",
                r#"{"phase":"a","message":"b"}"#,
                Some("http://127.0.0.1:1")
            )
            .0,
            403
        );
        assert_eq!(
            post(p, "/status", r#"{"phase":"a","message":"b"}"#, Some("null")).0,
            403
        );
        // No Content-Type: application/json (a "simple" cross-origin form post).
        let (status, _) = send(
            p,
            &format!(
                "POST /status HTTP/1.1\r\nHost: 127.0.0.1:{p}\r\nOrigin: http://127.0.0.1:{p}\r\n\
                 X-Metis-Token: {TOKEN}\r\nContent-Type: text/plain\r\nContent-Length: 2\r\n\r\n{{}}"
            ),
        );
        assert_eq!(status, 415);
        assert_eq!(send(p, "garbage\r\n\r\n").0, 400);
        assert_eq!(s.next_event(Duration::from_millis(100)), None);
    }

    #[test]
    fn reports_events_and_ends_the_session() {
        let s = server();
        let p = s.port();
        let hash = "aa".repeat(32);
        assert_eq!(
            post(
                p,
                "/status",
                r#"{"phase":"proving","message":"Proving…"}"#,
                None
            )
            .0,
            200
        );
        assert_eq!(
            post(p, "/submitting", r#"{"txHash":"zz","txId":"00"}"#, None).0,
            400
        );
        let body = format!(r#"{{"txHash":"{hash}","txId":"0011"}}"#);
        assert_eq!(post(p, "/submitting", &body, None).0, 200);
        // A second, different transaction is refused.
        let other = format!(r#"{{"txHash":"{}","txId":"0011"}}"#, "bb".repeat(32));
        assert_eq!(post(p, "/submitting", &other, None).0, 409);
        assert_eq!(post(p, "/closed", "{}", None).0, 200);
        let done = format!(
            r#"{{"txHash":"{hash}","txId":"0011","blockHeight":12,"blockTimeMs":1795059852000}}"#
        );
        assert_eq!(post(p, "/done", &done, None).0, 200);
        // The session is over.
        assert_eq!(get(p, "/notarize?token=ab12", "").0, 410);
        assert_eq!(
            post(p, "/failed", r#"{"code":"X","message":"y"}"#, None).0,
            410
        );
        let events: Vec<Event> =
            std::iter::from_fn(|| s.next_event(Duration::from_millis(200))).collect();
        assert_eq!(
            events,
            vec![
                Event::Status {
                    phase: "proving".into(),
                    message: "Proving…".into()
                },
                Event::Submitting {
                    tx_hash: hash.clone(),
                    tx_id: "0011".into()
                },
                Event::Closed,
                Event::Done {
                    tx_hash: hash,
                    tx_id: "0011".into(),
                    block_height: 12,
                    block_time_ms: Some(1_795_059_852_000)
                },
            ]
        );
    }

    #[test]
    fn failure_ends_the_session() {
        let s = server();
        let p = s.port();
        assert_eq!(
            post(
                p,
                "/failed",
                r#"{"code":"REJECTED","message":"no\u0007"}"#,
                None
            )
            .0,
            200
        );
        assert_eq!(
            s.next_event(Duration::from_secs(1)),
            Some(Event::Failed {
                code: "REJECTED".into(),
                message: "no".into()
            })
        );
        assert_eq!(get(p, "/session?token=ab12", "").0, 410);
    }

    #[test]
    fn page_files_must_be_built() {
        let missing = std::env::temp_dir().join("metis-connector-missing");
        let err = PageFiles::load(&missing).err().unwrap().to_string();
        assert!(err.contains("npm run build"), "{err}");
        let dir = page_dir();
        std::fs::write(dir.join("files.json"), r#"["../secret"]"#).unwrap();
        assert!(PageFiles::load(&dir).is_err());
    }

    #[test]
    fn confirms_through_the_indexer() {
        let c = [9u8; 32];
        let (url, _seen) =
            fake_indexer(200, reply(CONTRACT, TX, &state_with(c), 1_795_059_852_000));
        let endpoint = Endpoint::custom(&url).unwrap();
        let soon = Instant::now() + Duration::from_secs(5);
        assert_eq!(
            confirm(&endpoint, CONTRACT, TX, &c, soon, Duration::from_millis(10)),
            Confirmation::Confirmed {
                tx_hash: TX.to_ascii_lowercase(),
                block_height: 179_926,
                block_time_ms: 1_795_059_852_000
            }
        );
        let (url, _seen) =
            fake_indexer(200, reply(CONTRACT, TX, &state_with(c), 1_795_059_852_000));
        let endpoint = Endpoint::custom(&url).unwrap();
        assert!(matches!(
            confirm(&endpoint, CONTRACT, TX, &[1; 32], soon, Duration::from_millis(10)),
            Confirmation::Rejected(why) if why.contains("not in the contract state")
        ));
        // Not indexed (yet): gives up at the deadline.
        let (url, _seen) = fake_indexer(200, r#"{"data":{"contractAction":null}}"#.into());
        let endpoint = Endpoint::custom(&url).unwrap();
        assert_eq!(
            confirm(
                &endpoint,
                CONTRACT,
                TX,
                &c,
                Instant::now(),
                Duration::from_millis(10)
            ),
            Confirmation::NotYet(None)
        );
    }
}
