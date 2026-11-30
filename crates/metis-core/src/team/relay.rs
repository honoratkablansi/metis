//! The relay (`docs/TEAMS.md` §6.2): `metis relay`, a small self-hostable
//! server that stores teams' encrypted events and blobs, and
//! [`RelayCarrier`], the client side.
//!
//! The relay can't read anything: events are signed and encrypted before
//! they reach it, blobs are encrypted. It checks that each event is signed
//! by its author's key log, and keeps a per-team access list:
//!
//! - the first identity to post to a team becomes its lead on this relay
//!   (trust on first use; with the team contract, leads come from the chain);
//! - an unknown identity may post one event, its join request (its identity
//!   event, sequence 1), and nothing else, and can't read;
//! - leads allow or remove members (`POST …/access`, signed).
//!
//! Requests other than event uploads carry a `Metis-Auth` header:
//! `<identity id hex>.<key generation>.<unix time>.<signature, base64>`,
//! the signature covering `metis:relay:v1\n<METHOD>\n<path and query>\n<time>`.
//! HTTPS comes from a reverse proxy in front.

use std::io::Read as _;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow, bail};
use rusqlite::{Connection, OptionalExtension as _, params};
use serde_json::{Value, json};

use super::carrier::Carrier;
use super::crypto::{from_b64, from_hex_n, to_b64, to_hex};
use super::event::{Author, Event};
use super::identity::{IdentityId, KeyGeneration, KeyLog, verify_signature};

const MAX_EVENT: usize = 1 << 20;
const MAX_BLOB: usize = 64 << 20;
const AUTH_SKEW_SECS: i64 = 300;
const MAX_WAIT: Duration = Duration::from_secs(30);

// ----- server -------------------------------------------------------------

pub struct Relay {
    db: Mutex<Connection>,
    /// Requests being handled (long polls included).
    active: std::sync::atomic::AtomicUsize,
}

/// Requests handled at once; more are refused with 503.
const MAX_ACTIVE: usize = 64;

#[derive(Debug)]
struct HttpError(u16, String);

impl From<anyhow::Error> for HttpError {
    fn from(e: anyhow::Error) -> Self {
        HttpError(400, format!("{e:#}"))
    }
}

impl From<rusqlite::Error> for HttpError {
    fn from(e: rusqlite::Error) -> Self {
        HttpError(500, format!("storage: {e}"))
    }
}

fn err<T>(code: u16, msg: impl Into<String>) -> Result<T, HttpError> {
    Err(HttpError(code, msg.into()))
}

impl Relay {
    pub fn open(path: &Path) -> Result<Self> {
        Self::with_connection(Connection::open(path)?)
    }

    pub fn in_memory() -> Result<Self> {
        Self::with_connection(Connection::open_in_memory()?)
    }

    fn with_connection(conn: Connection) -> Result<Self> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE IF NOT EXISTS events (
                n INTEGER PRIMARY KEY AUTOINCREMENT,
                team TEXT NOT NULL, id BLOB NOT NULL, author BLOB, raw BLOB NOT NULL,
                UNIQUE (team, id));
             CREATE TABLE IF NOT EXISTS keylogs (team TEXT NOT NULL, author BLOB NOT NULL, log TEXT NOT NULL,
                PRIMARY KEY (team, author));
             CREATE TABLE IF NOT EXISTS access (team TEXT NOT NULL, author BLOB NOT NULL, role TEXT NOT NULL,
                PRIMARY KEY (team, author));
             CREATE TABLE IF NOT EXISTS blobs (team TEXT NOT NULL, id BLOB NOT NULL, bytes BLOB NOT NULL,
                PRIMARY KEY (team, id));",
        )?;
        Ok(Self {
            db: Mutex::new(conn),
            active: std::sync::atomic::AtomicUsize::new(0),
        })
    }

    /// Serve until the process ends. One thread per request (long polls wait).
    pub fn serve(self: Arc<Self>, listen: &str) -> Result<()> {
        let server = tiny_http::Server::http(listen)
            .map_err(|e| anyhow!("can't listen on {listen}: {e}"))?;
        eprintln!("metis relay listening on {listen}");
        self.serve_on(Arc::new(server));
        Ok(())
    }

    pub fn serve_on(self: Arc<Self>, server: Arc<tiny_http::Server>) {
        use std::sync::atomic::Ordering;
        for request in server.incoming_requests() {
            if self.active.fetch_add(1, Ordering::SeqCst) >= MAX_ACTIVE {
                self.active.fetch_sub(1, Ordering::SeqCst);
                let _ =
                    request.respond(tiny_http::Response::from_string("busy").with_status_code(503));
                continue;
            }
            let relay = self.clone();
            std::thread::spawn(move || {
                relay.respond(request);
                relay.active.fetch_sub(1, Ordering::SeqCst);
            });
        }
    }

    fn respond(&self, mut request: tiny_http::Request) {
        let method = request.method().as_str().to_string();
        let url = request.url().to_string();
        let auth = request
            .headers()
            .iter()
            .find(|h| h.field.equiv("Metis-Auth"))
            .map(|h| h.value.as_str().to_string());
        // Route first: only blob uploads may be large, and the size the
        // client announces is checked before anything is read.
        let path = url.split('?').next().unwrap_or("");
        let is_blob = path.split('/').filter(|p| !p.is_empty()).nth(3) == Some("blobs");
        let limit = if is_blob && method == "PUT" {
            MAX_BLOB
        } else {
            MAX_EVENT
        };
        if request.body_length().is_some_and(|n| n > limit) {
            let _ = request
                .respond(tiny_http::Response::from_string("too large").with_status_code(413));
            return;
        }
        let mut body = vec![];
        let read = request
            .as_reader()
            .take(limit as u64 + 1)
            .read_to_end(&mut body);
        let result = match read {
            Err(e) => err(400, format!("reading the body: {e}")),
            Ok(_) if body.len() > limit => err(413, "too large"),
            Ok(_) => self.handle(&method, &url, auth.as_deref(), &body),
        };
        let response = match result {
            Ok((ctype, bytes)) => tiny_http::Response::from_data(bytes).with_header(
                tiny_http::Header::from_bytes("Content-Type", ctype).expect("static header"),
            ),
            Err(HttpError(code, msg)) => {
                tiny_http::Response::from_data(json!({"error": msg}).to_string().into_bytes())
                    .with_status_code(code)
                    .with_header(
                        tiny_http::Header::from_bytes("Content-Type", "application/json")
                            .expect("static header"),
                    )
            }
        };
        let _ = request.respond(response);
    }

    fn handle(
        &self,
        method: &str,
        url: &str,
        auth: Option<&str>,
        body: &[u8],
    ) -> Result<(&'static str, Vec<u8>), HttpError> {
        let (path, query) = url.split_once('?').unwrap_or((url, ""));
        let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
        let team = match parts.as_slice() {
            ["v1", "teams", team, ..] => *team,
            ["v1", "health"] => return Ok(("application/json", br#"{"ok":true}"#.to_vec())),
            _ => return err(404, "not found"),
        };
        if team.is_empty()
            || team.len() > 64
            || !team.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
        {
            return err(400, "not a team id");
        }
        match (method, &parts[3..]) {
            ("PUT", ["events"]) => self.put_event(team, body),
            ("GET", ["events"]) => {
                let who = self.authorize(team, method, url, auth, body, false)?;
                let _ = who;
                let after: i64 = query_param(query, "after")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0);
                let wait = query_param(query, "wait")
                    .and_then(|v| v.parse::<u64>().ok())
                    .map(Duration::from_secs)
                    .unwrap_or_default();
                self.get_events(team, after, wait.min(MAX_WAIT))
            }
            ("DELETE", ["events", "mine"]) => {
                // Pruning (`docs/TEAMS.md` §7): an author removes their own
                // events claimed before a date, once the leads adopted it.
                let who = self.authorize(team, method, url, auth, body, false)?;
                let before = query_param(query, "before").unwrap_or("");
                if before.len() < 10 {
                    return err(400, "before=YYYY-MM-DD is required");
                }
                let db = self.db.lock().expect("relay db");
                let rows: Vec<(i64, Vec<u8>)> = {
                    let mut st =
                        db.prepare("SELECT n, raw FROM events WHERE team = ?1 AND author = ?2")?;
                    st.query_map(params![team, &who[..]], |r| Ok((r.get(0)?, r.get(1)?)))?
                        .collect::<rusqlite::Result<_>>()?
                };
                let mut removed = 0;
                for (n, raw) in rows {
                    if let Ok(ev) = Event::from_bytes(&raw)
                        && ev.time.as_str() < before
                    {
                        db.execute("DELETE FROM events WHERE n = ?1", params![n])?;
                        removed += 1;
                    }
                }
                Ok((
                    "application/json",
                    json!({"removed": removed}).to_string().into_bytes(),
                ))
            }
            ("POST", ["access"]) => {
                self.authorize(team, method, url, auth, body, true)?;
                let v: Value =
                    serde_json::from_slice(body).map_err(|e| HttpError(400, e.to_string()))?;
                let member: IdentityId =
                    from_hex_n(v.get("member").and_then(Value::as_str).unwrap_or(""))?;
                let role = match v.get("role").and_then(Value::as_str) {
                    Some("member") => "member",
                    Some("lead") => "lead",
                    Some("removed") => "removed",
                    _ => return err(400, "role must be member, lead or removed"),
                };
                self.db.lock().expect("relay db").execute(
                    "INSERT INTO access (team, author, role) VALUES (?1, ?2, ?3) ON CONFLICT(team, author) DO UPDATE SET role = ?3",
                    params![team, &member[..], role],
                )?;
                Ok(("application/json", br#"{"ok":true}"#.to_vec()))
            }
            ("PUT", ["blobs", id]) => {
                self.authorize(team, method, url, auth, body, false)?;
                let id: [u8; 32] = from_hex_n(id)?;
                let db = self.db.lock().expect("relay db");
                let existing: Option<Vec<u8>> = db
                    .query_row(
                        "SELECT bytes FROM blobs WHERE team = ?1 AND id = ?2",
                        params![team, &id[..]],
                        |r| r.get(0),
                    )
                    .optional()?;
                match existing {
                    Some(b) if b == body => {}
                    Some(_) => return err(409, "a different blob already has this id"),
                    None => {
                        db.execute(
                            "INSERT INTO blobs (team, id, bytes) VALUES (?1, ?2, ?3)",
                            params![team, &id[..], body],
                        )?;
                    }
                }
                Ok(("application/json", br#"{"ok":true}"#.to_vec()))
            }
            ("GET", ["blobs", id]) => {
                self.authorize(team, method, url, auth, body, false)?;
                let id: [u8; 32] = from_hex_n(id)?;
                let bytes: Option<Vec<u8>> = self
                    .db
                    .lock()
                    .expect("relay db")
                    .query_row(
                        "SELECT bytes FROM blobs WHERE team = ?1 AND id = ?2",
                        params![team, &id[..]],
                        |r| r.get(0),
                    )
                    .optional()?;
                match bytes {
                    Some(b) => Ok(("application/octet-stream", b)),
                    None => err(404, "no such blob"),
                }
            }
            _ => err(404, "not found"),
        }
    }

    fn role(&self, team: &str, author: &IdentityId) -> Result<Option<String>, HttpError> {
        Ok(self
            .db
            .lock()
            .expect("relay db")
            .query_row(
                "SELECT role FROM access WHERE team = ?1 AND author = ?2",
                params![team, &author[..]],
                |r| r.get(0),
            )
            .optional()?)
    }

    fn key_log(&self, team: &str, author: &IdentityId) -> Result<Option<KeyLog>, HttpError> {
        let text: Option<String> = self
            .db
            .lock()
            .expect("relay db")
            .query_row(
                "SELECT log FROM keylogs WHERE team = ?1 AND author = ?2",
                params![team, &author[..]],
                |r| r.get(0),
            )
            .optional()?;
        Ok(text
            .and_then(|t| serde_json::from_str(&t).ok())
            .and_then(|v: Value| KeyLog::from_json(&v).ok()))
    }

    /// Check a `Metis-Auth` header: a signature by a lead or member of the
    /// team (a lead if `lead_only`) over this request, made just now.
    fn authorize(
        &self,
        team: &str,
        method: &str,
        url: &str,
        auth: Option<&str>,
        body: &[u8],
        lead_only: bool,
    ) -> Result<IdentityId, HttpError> {
        let Some(auth) = auth else {
            return err(401, "sign the request (Metis-Auth)");
        };
        let parts: Vec<&str> = auth.split('.').collect();
        let [id, generation, ts, sig] = parts.as_slice() else {
            return err(401, "malformed Metis-Auth");
        };
        let id: IdentityId =
            from_hex_n(id).map_err(|_| HttpError(401, "malformed Metis-Auth".into()))?;
        let generation: usize = generation
            .parse()
            .map_err(|_| HttpError(401, "malformed Metis-Auth".into()))?;
        let ts: i64 = ts
            .parse()
            .map_err(|_| HttpError(401, "malformed Metis-Auth".into()))?;
        if (chrono::Utc::now().timestamp() - ts).abs() > AUTH_SKEW_SECS {
            return err(401, "request time too far from the relay's clock");
        }
        let sig: [u8; 64] = from_b64(sig)
            .ok()
            .and_then(|b| b.as_slice().try_into().ok())
            .ok_or_else(|| HttpError(401, "malformed Metis-Auth".into()))?;
        let log = self
            .key_log(team, &id)?
            .ok_or_else(|| HttpError(403, "unknown identity".into()))?;
        let gens = log
            .verify(&id)
            .map_err(|_| HttpError(403, "damaged key log".into()))?;
        // Only the identity's newest key: a replaced key is refused.
        if generation + 1 != gens.len() {
            return err(403, "signed with a replaced or unknown key");
        }
        if !verify_signature(
            &gens[generation].sign,
            &auth_message(method, url, ts, body),
            &sig,
        ) {
            return err(401, "bad signature");
        }
        match self.role(team, &id)?.as_deref() {
            Some("lead") => Ok(id),
            Some("member") if !lead_only => Ok(id),
            Some("member") => err(403, "leads only"),
            _ => err(403, "not a member of this team on this relay"),
        }
    }

    fn put_event(&self, team: &str, body: &[u8]) -> Result<(&'static str, Vec<u8>), HttpError> {
        let ev = Event::from_bytes(body)?;
        if ev.team != team {
            return err(400, "event is for another team");
        }
        if ev.to_bytes() != body {
            return err(400, "event isn't in canonical form");
        }
        let Author::Id(author) = ev.author else {
            // Anonymous events carry no signature: the relay can't tell a
            // member's from anyone's, so it caps them; members accept one
            // only once its id is anchored on-chain with a membership proof.
            if body.len() > 64 * 1024 {
                return err(413, "anonymous updates are limited to 64 KB");
            }
            let db = self.db.lock().expect("relay db");
            let known: bool = db
                .prepare("SELECT 1 FROM access WHERE team = ?1 LIMIT 1")?
                .exists(params![team])?;
            let count: i64 = db.query_row(
                "SELECT COUNT(*) FROM events WHERE team = ?1 AND author IS NULL",
                params![team],
                |r| r.get(0),
            )?;
            if !known || count >= 10_000 {
                return err(
                    403,
                    "this relay takes no more anonymous updates for this team",
                );
            }
            db.execute(
                "INSERT OR IGNORE INTO events (team, id, author, raw) VALUES (?1, ?2, NULL, ?3)",
                params![team, &ev.id()[..], body],
            )?;
            return Ok(("application/json", br#"{"ok":true}"#.to_vec()));
        };
        // Key log: from this event if it carries one, else what we have.
        let mut log = self.key_log(team, &author)?;
        if let Some(l) = &ev.key_log {
            l.verify(&author)
                .map_err(|e| HttpError(400, format!("key log: {e}")))?;
            if log
                .as_ref()
                .is_none_or(|old| l.rotations.len() > old.rotations.len())
            {
                log = Some(l.clone());
            }
        }
        let Some(log) = log else {
            return err(
                403,
                "unknown identity: its first event must carry its key log",
            );
        };
        let gens = log
            .verify(&author)
            .map_err(|e| HttpError(400, e.to_string()))?;
        let Some(est) = gens.get(ev.key_gen as usize) else {
            return err(403, "unknown key generation");
        };
        if !ev.signature_valid(&est.sign) {
            return err(403, "bad signature");
        }
        let db = self.db.lock().expect("relay db");
        let team_known: bool = db
            .prepare("SELECT 1 FROM access WHERE team = ?1 LIMIT 1")?
            .exists(params![team])?;
        let role: Option<String> = db
            .query_row(
                "SELECT role FROM access WHERE team = ?1 AND author = ?2",
                params![team, &author[..]],
                |r| r.get(0),
            )
            .optional()?;
        let join_request = ev.seq == 1 && ev.key_log.is_some();
        match role.as_deref() {
            Some("lead" | "member") => {}
            Some("removed") => return err(403, "removed from this team"),
            // One event per pending identity: its join request. Anything
            // more waits until a lead accepts them.
            Some("pending") => {
                let stored: i64 = db.query_row(
                    "SELECT COUNT(*) FROM events WHERE team = ?1 AND author = ?2",
                    params![team, &author[..]],
                    |r| r.get(0),
                )?;
                if stored > 0 || !join_request {
                    return err(403, "waiting for a lead to accept you on this relay");
                }
            }
            Some(_) => return err(403, "waiting for a lead to accept you on this relay"),
            None if !team_known && join_request => {
                db.execute(
                    "INSERT INTO access (team, author, role) VALUES (?1, ?2, 'lead')",
                    params![team, &author[..]],
                )?;
            }
            None if join_request => {
                db.execute(
                    "INSERT INTO access (team, author, role) VALUES (?1, ?2, 'pending')",
                    params![team, &author[..]],
                )?;
            }
            None => return err(403, "not a member of this team on this relay"),
        }
        db.execute(
            "INSERT INTO keylogs (team, author, log) VALUES (?1, ?2, ?3) ON CONFLICT(team, author) DO UPDATE SET log = ?3",
            params![team, &author[..], log.to_json().to_string()],
        )?;
        db.execute(
            "INSERT OR IGNORE INTO events (team, id, author, raw) VALUES (?1, ?2, ?3, ?4)",
            params![team, &ev.id()[..], &author[..], body],
        )?;
        Ok(("application/json", br#"{"ok":true}"#.to_vec()))
    }

    fn get_events(
        &self,
        team: &str,
        after: i64,
        wait: Duration,
    ) -> Result<(&'static str, Vec<u8>), HttpError> {
        let deadline = Instant::now() + wait;
        loop {
            let rows: Vec<(i64, Vec<u8>)> = {
                let db = self.db.lock().expect("relay db");
                let mut st = db.prepare(
                    "SELECT n, raw FROM events WHERE team = ?1 AND n > ?2 ORDER BY n LIMIT 500",
                )?;
                st.query_map(params![team, after], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<rusqlite::Result<_>>()?
            };
            if !rows.is_empty() || Instant::now() >= deadline {
                let cursor = rows.last().map_or(after, |r| r.0);
                let events: Vec<String> = rows.iter().map(|r| to_b64(&r.1)).collect();
                return Ok((
                    "application/json",
                    json!({"cursor": cursor, "events": events})
                        .to_string()
                        .into_bytes(),
                ));
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }
}

fn query_param<'a>(query: &'a str, name: &str) -> Option<&'a str> {
    query
        .split('&')
        .find_map(|kv| kv.strip_prefix(name)?.strip_prefix('='))
}

/// What a `Metis-Auth` signature covers: the request line, the time and
/// the body's hash (so a captured header can't carry another body).
fn auth_message(method: &str, url: &str, ts: i64, body: &[u8]) -> Vec<u8> {
    format!(
        "metis:relay:v1\n{method}\n{url}\n{ts}\n{}",
        to_hex(&super::blob::sha256(body))
    )
    .into_bytes()
}

// ----- client -------------------------------------------------------------

/// A carrier over a relay.
pub struct RelayCarrier {
    base: String,
    team: String,
    me: IdentityId,
    keys: KeyGeneration,
    cursor: i64,
    agent: ureq::Agent,
}

impl RelayCarrier {
    pub fn new(base: &str, team: &str, me: IdentityId, keys: KeyGeneration) -> Result<Self> {
        let base = base.trim_end_matches('/').to_string();
        if !(base.starts_with("https://")
            || base.starts_with("http://127.0.0.1")
            || base.starts_with("http://localhost"))
        {
            bail!("a relay needs an https:// address (plain http only for 127.0.0.1 or localhost)");
        }
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(60)))
            .http_status_as_error(false)
            .build()
            .into();
        Ok(Self {
            base,
            team: team.to_string(),
            me,
            keys,
            cursor: 0,
            agent,
        })
    }

    fn auth(&self, method: &str, path_and_query: &str) -> String {
        self.auth_body(method, path_and_query, b"")
    }

    fn auth_body(&self, method: &str, path_and_query: &str, body: &[u8]) -> String {
        let ts = chrono::Utc::now().timestamp();
        let sig = self
            .keys
            .sign(&auth_message(method, path_and_query, ts, body));
        format!(
            "{}.{}.{ts}.{}",
            to_hex(&self.me),
            self.keys.generation,
            to_b64(&sig)
        )
    }

    fn url(&self, rest: &str) -> (String, String) {
        let path = format!("/v1/teams/{}/{rest}", self.team);
        (format!("{}{path}", self.base), path)
    }

    fn check(status: u16, body: &[u8], what: &str) -> Result<()> {
        if (200..300).contains(&status) {
            return Ok(());
        }
        let msg = serde_json::from_slice::<Value>(body)
            .ok()
            .and_then(|v| v.get("error").and_then(Value::as_str).map(String::from))
            .unwrap_or_else(|| format!("HTTP {status}"));
        bail!("relay refused {what}: {msg}")
    }

    /// Allow a member on the relay, or remove them (leads only).
    pub fn set_access(&mut self, member: &IdentityId, role: &str) -> Result<()> {
        let (url, path) = self.url("access");
        let body = json!({"member": to_hex(member), "role": role}).to_string();
        let mut resp = self
            .agent
            .post(&url)
            .header(
                "Metis-Auth",
                &self.auth_body("POST", &path, body.as_bytes()),
            )
            .send(body.as_bytes())
            .context("reaching the relay")?;
        let status = resp.status().as_u16();
        let body = resp.body_mut().read_to_vec()?;
        Self::check(status, &body, "the access change")
    }
}

impl Carrier for RelayCarrier {
    fn publish(&mut self, event: &Event) -> Result<()> {
        let (url, path) = self.url("events");
        let mut resp = self
            .agent
            .put(&url)
            .header(
                "Metis-Auth",
                &self.auth_body("PUT", &path, &event.to_bytes()),
            )
            .send(&event.to_bytes()[..])
            .context("reaching the relay")?;
        let status = resp.status().as_u16();
        let body = resp.body_mut().read_to_vec()?;
        Self::check(status, &body, "an event")
    }

    fn fetch_new(&mut self) -> Result<Vec<Vec<u8>>> {
        let mut out = vec![];
        loop {
            let (url, path) = self.url(&format!("events?after={}", self.cursor));
            let mut resp = self
                .agent
                .get(&url)
                .header("Metis-Auth", &self.auth("GET", &path))
                .call()
                .context("reaching the relay")?;
            let status = resp.status().as_u16();
            let body = resp.body_mut().read_to_vec()?;
            if status == 403 && out.is_empty() {
                // Not accepted yet (a join request is waiting): nothing to read.
                return Ok(out);
            }
            Self::check(status, &body, "reading events")?;
            let v: Value = serde_json::from_slice(&body)?;
            let events = v
                .get("events")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            for e in &events {
                out.push(from_b64(e.as_str().unwrap_or(""))?);
            }
            self.cursor = v
                .get("cursor")
                .and_then(Value::as_i64)
                .unwrap_or(self.cursor);
            if events.len() < 500 {
                return Ok(out);
            }
        }
    }

    fn put_blob(&mut self, id: &[u8; 32], ciphertext: &[u8]) -> Result<()> {
        let (url, path) = self.url(&format!("blobs/{}", to_hex(id)));
        let mut resp = self
            .agent
            .put(&url)
            .header("Metis-Auth", &self.auth_body("PUT", &path, ciphertext))
            .send(ciphertext)
            .context("reaching the relay")?;
        let status = resp.status().as_u16();
        let body = resp.body_mut().read_to_vec()?;
        Self::check(status, &body, "a file")
    }

    fn get_blob(&mut self, id: &[u8; 32]) -> Result<Option<Vec<u8>>> {
        let (url, path) = self.url(&format!("blobs/{}", to_hex(id)));
        let mut resp = self
            .agent
            .get(&url)
            .header("Metis-Auth", &self.auth("GET", &path))
            .call()
            .context("reaching the relay")?;
        let status = resp.status().as_u16();
        let body = resp
            .body_mut()
            .with_config()
            .limit(MAX_BLOB as u64)
            .read_to_vec()?;
        if status == 404 {
            return Ok(None);
        }
        Self::check(status, &body, "a file")?;
        Ok(Some(body))
    }

    fn set_access(&mut self, member: &IdentityId, role: &str) -> Result<()> {
        RelayCarrier::set_access(self, member, role)
    }

    fn prune_before(&mut self, _author: &[u8; 32], before: &str) -> Result<usize> {
        let (url, path) = self.url(&format!("events/mine?before={before}"));
        let mut resp = self
            .agent
            .delete(&url)
            .header("Metis-Auth", &self.auth("DELETE", &path))
            .call()
            .context("reaching the relay")?;
        let status = resp.status().as_u16();
        let body = resp.body_mut().read_to_vec()?;
        Self::check(status, &body, "pruning")?;
        let v: Value = serde_json::from_slice(&body)?;
        Ok(v.get("removed").and_then(Value::as_u64).unwrap_or(0) as usize)
    }

    fn describe(&self) -> String {
        format!("relay {}", self.base)
    }
}

/// `metis relay --listen <addr> --data <dir>`.
pub fn run(args: &[String]) -> i32 {
    let flag = |name: &str| {
        args.iter()
            .position(|a| a == name)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let listen = flag("--listen").unwrap_or_else(|| "127.0.0.1:8787".into());
    let Some(dir) = flag("--data") else {
        eprintln!("metis relay: --data <dir> is required");
        return 2;
    };
    let result = std::fs::create_dir_all(&dir)
        .map_err(anyhow::Error::from)
        .and_then(|()| Relay::open(&Path::new(&dir).join("relay.db")))
        .and_then(|r| Arc::new(r).serve(&listen));
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("metis relay: {e:#}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::store::{NewItem, Store};
    use crate::team::Identity;
    use crate::team::event::TaskStatus;
    use crate::team::identity::IdentityRoot;
    use crate::team::keystore::MemoryKeyStore;
    use crate::team::session::{Session, create_team, invite, join};
    use crate::team::verify::{Facts, Membership, Role};

    fn start() -> String {
        let server = Arc::new(tiny_http::Server::http("127.0.0.1:0").unwrap());
        let addr = server.server_addr().to_ip().unwrap();
        let relay = Arc::new(Relay::in_memory().unwrap());
        std::thread::spawn(move || relay.serve_on(server));
        format!("http://127.0.0.1:{}", addr.port())
    }

    fn person(b: u8) -> (Store, Identity) {
        let me = Identity::restore(
            &IdentityRoot::from_bytes([b; 32]).phrase(),
            0,
            &MemoryKeyStore::default(),
        )
        .unwrap();
        (crate::store::tests::store(), me)
    }

    #[test]
    fn lead_and_member_through_a_relay() {
        let base = start();
        let (mut ls, lead) = person(1);
        let project = ls.add_project("Launch", "", "blue").unwrap();
        let carrier_json = json!({"relay": base});
        let team = create_team(
            &mut ls,
            &lead,
            "Lea",
            project,
            "Launch",
            carrier_json.clone(),
        )
        .unwrap();
        let uuid = ls.team(team).unwrap().unwrap().uuid;
        let facts = Facts {
            team: uuid.clone(),
            leads: BTreeSet::from([lead.id]),
            membership: Membership::Roster,
            chain_members: BTreeSet::new(),
            anon_anchored: BTreeSet::new(),
        };
        ls.add_item(NewItem {
            project_id: project,
            section_id: None,
            parent_id: None,
            content: "Spec",
            priority: 4,
            due: None,
            due_time: None,
            labels: &[],
            at_start: false,
        })
        .unwrap();
        let mut lc = RelayCarrier::new(&base, &uuid, lead.id, lead.current().clone()).unwrap();
        Session::open(&mut ls, team, &lead)
            .unwrap()
            .sync(&mut lc, &facts)
            .unwrap();

        let (mut ms, member) = person(2);
        let inv = invite(&mut ls, team, carrier_json).unwrap();
        let mteam = join(&mut ms, &member, "Max", &inv).unwrap();
        let mut mc = RelayCarrier::new(&base, &uuid, member.id, member.current().clone()).unwrap();
        // The join request goes through; reading doesn't, yet.
        let out = Session::open(&mut ms, mteam, &member)
            .unwrap()
            .sync(&mut mc, &facts)
            .unwrap();
        assert!(out.view.tasks.is_empty());
        // A second event before acceptance is refused.
        assert!(
            Session::open(&mut ms, mteam, &member)
                .unwrap()
                .comment("x", "too early", None)
                .is_err(),
            "no key yet"
        );

        let out = Session::open(&mut ls, team, &lead)
            .unwrap()
            .sync(&mut lc, &facts)
            .unwrap();
        assert_eq!(out.join_requests.len(), 1);
        Session::open(&mut ls, team, &lead)
            .unwrap()
            .accept(&facts, &member.id, "Max")
            .unwrap();
        lc.set_access(&member.id, "member").unwrap();
        Session::open(&mut ls, team, &lead)
            .unwrap()
            .sync(&mut lc, &facts)
            .unwrap();

        let out = Session::open(&mut ms, mteam, &member)
            .unwrap()
            .sync(&mut mc, &facts)
            .unwrap();
        let task = out.view.tasks.keys().next().unwrap().clone();
        {
            let mut s = Session::open(&mut ms, mteam, &member).unwrap();
            s.commit(&task).unwrap();
            s.set_status(&task, TaskStatus::InProgress, None).unwrap();
            s.sync(&mut mc, &facts).unwrap();
        }
        let out = Session::open(&mut ls, team, &lead)
            .unwrap()
            .sync(&mut lc, &facts)
            .unwrap();
        assert_eq!(out.view.tasks[&task].committed, Some(member.id));

        // Blobs need a member; a removed member can't read any more.
        mc.put_blob(&[7; 32], b"ciphertext").unwrap();
        assert_eq!(
            lc.get_blob(&[7; 32]).unwrap().as_deref(),
            Some(&b"ciphertext"[..])
        );
        lc.set_access(&member.id, "removed").unwrap();
        assert!(mc.get_blob(&[7; 32]).is_err());
        assert!(
            mc.fetch_new().unwrap().is_empty(),
            "refused reads come back empty"
        );
        let out = Session::open(&mut ls, team, &lead)
            .unwrap()
            .sync(&mut lc, &facts)
            .unwrap();
        assert_eq!(
            out.view.people[&member.id].role,
            Role::Member,
            "relay access is separate from team membership"
        );

        // Pruning removes only the caller's own events.
        let total = RelayCarrier::new(&base, &uuid, lead.id, lead.current().clone())
            .unwrap()
            .fetch_new()
            .unwrap()
            .len();
        let removed = lc.prune_before(&lead.id, "2999-01-01").unwrap();
        assert!(removed > 0);
        let left = RelayCarrier::new(&base, &uuid, lead.id, lead.current().clone())
            .unwrap()
            .fetch_new()
            .unwrap();
        assert_eq!(left.len(), total - removed);
        assert!(
            left.iter()
                .all(|raw| Event::from_bytes(raw).unwrap().author == Author::Id(member.id))
        );
    }

    #[test]
    fn refusals() {
        let base = start();
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .build()
            .into();
        let team = "0b5e6c1a-1111-4000-8000-000000000003";
        // Unsigned read.
        let resp = agent
            .get(&format!("{base}/v1/teams/{team}/events"))
            .call()
            .unwrap();
        assert_eq!(resp.status().as_u16(), 401);
        // Garbage event.
        let resp = agent
            .put(&format!("{base}/v1/teams/{team}/events"))
            .send(&b"{}"[..])
            .unwrap();
        assert_eq!(resp.status().as_u16(), 400);
        // A stranger's non-join event.
        let (_, stranger) = person(3);
        let key = crate::team::event::TeamKey::generate(0).unwrap();
        let mut pos = crate::team::LogPosition {
            seq: 4,
            tip: Some([1; 32]),
        };
        let ev = pos
            .append(
                team,
                &stranger,
                "t".into(),
                &crate::team::event::Body::TaskCommit { task: "x".into() },
                crate::team::event::Sealing::Team(&key),
            )
            .unwrap();
        let mut c =
            RelayCarrier::new(&base, team, stranger.id, stranger.current().clone()).unwrap();
        assert!(c.publish(&ev).is_err());
        // A tampered event.
        let mut pos = crate::team::LogPosition::default();
        let mut ev = pos
            .append(
                team,
                &stranger,
                "t".into(),
                &crate::team::event::Body::Identity {
                    name: "S".into(),
                    chain: None,
                },
                crate::team::event::Sealing::Team(&key),
            )
            .unwrap();
        ev.time = "changed".into();
        assert!(c.publish(&ev).is_err());
        // Plain http to anything but localhost is refused by the client.
        assert!(
            RelayCarrier::new(
                "http://example.org",
                team,
                stranger.id,
                stranger.current().clone()
            )
            .is_err()
        );
    }
}
