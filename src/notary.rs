//! Notarize: canonical snapshots, salted commitments and proof files
//! (`docs/NOTARIZE.md`).
//!
//! Phase N0 is everything that works offline: snapshot, salt, commitment,
//! the `notarizations` records, proof export and the offline half of
//! `metis verify-proof`. Nothing here touches the network.

use anyhow::{Context as _, Result, bail};
use base64::Engine as _;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use crate::store::{Id, Item, NewNotarization, Notarization, Store, StoredDates};

pub const SNAPSHOT_SCHEMA: &str = "metis.snapshot.v1";
pub const PROOF_FORMAT: &str = "metis.proof.v1";
pub const DOMAIN_STR: &str = "metis:notary:v1";
/// `DOMAIN_STR` as UTF-8, zero-padded to 32 bytes (Compact's `pad(32, …)`).
pub const DOMAIN: [u8; 32] = pad32(DOMAIN_STR);
/// Network recorded on new notarizations (§4: the default is Preview).
#[cfg(test)]
pub const DEFAULT_NETWORK: &str = "preview";

const fn pad32(s: &str) -> [u8; 32] {
    let src = s.as_bytes();
    let mut out = [0u8; 32];
    let mut i = 0;
    while i < src.len() {
        out[i] = src[i];
        i += 1;
    }
    out
}

/// What gets notarized.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Task(Id),
    Project(Id),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapshotKind {
    Task,
    Project,
    /// A week of habits, sealed (`habit_seal.rs`); the proof shows no habit.
    HabitSeal,
    /// One habit's week from a seal.
    HabitWeek,
}

impl SnapshotKind {
    pub fn as_str(self) -> &'static str {
        match self {
            SnapshotKind::Task => "task",
            SnapshotKind::Project => "project",
            SnapshotKind::HabitSeal => "habit seal",
            SnapshotKind::HabitWeek => "habit week",
        }
    }
}

// ----- commitment ----------------------------------------------------------

/// SHA-256 of the exact snapshot bytes.
pub fn digest(snapshot: &[u8]) -> [u8; 32] {
    Sha256::digest(snapshot).into()
}

/// SHA-256(salt ‖ domain ‖ digest): Compact's
/// `persistentCommit<Vector<2, Bytes<32>>>([pad(32, "metis:notary:v1"), digest], salt)`.
pub fn commitment(salt: &[u8; 32], digest: &[u8; 32]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(salt);
    h.update(DOMAIN);
    h.update(digest);
    h.finalize().into()
}

/// 32 bytes from the OS random generator, new for every notarization.
pub fn new_salt() -> Result<[u8; 32]> {
    let mut salt = [0u8; 32];
    getrandom::fill(&mut salt).context("the OS random generator is unavailable")?;
    Ok(salt)
}

// ----- canonical snapshot --------------------------------------------------

/// Canonical `metis.snapshot.v1` bytes for a task, taken now.
pub fn snapshot_task(store: &Store, item_id: Id) -> Result<Vec<u8>> {
    snapshot_task_at(store, item_id, Utc::now())
}

/// Canonical `metis.snapshot.v1` bytes for a project, taken now.
pub fn snapshot_project(store: &Store, project_id: Id) -> Result<Vec<u8>> {
    snapshot_project_at(store, project_id, Utc::now())
}

pub fn snapshot(store: &Store, target: Target) -> Result<Vec<u8>> {
    match target {
        Target::Task(id) => snapshot_task(store, id),
        Target::Project(id) => snapshot_project(store, id),
    }
}

pub(crate) fn snapshot_task_at(
    store: &Store,
    item_id: Id,
    taken_at: DateTime<Utc>,
) -> Result<Vec<u8>> {
    let item = store
        .item(item_id)
        .with_context(|| format!("no task with id {item_id}"))?;
    let dates = store.stored_dates()?;
    Ok(canonical_json(&json!({
        "kind": SnapshotKind::Task.as_str(),
        "schema": SNAPSHOT_SCHEMA,
        "taken_at": format_taken_at(taken_at),
        "task": task_value(store, item, &dates),
    })))
}

pub(crate) fn snapshot_project_at(
    store: &Store,
    project_id: Id,
    taken_at: DateTime<Utc>,
) -> Result<Vec<u8>> {
    let project = store
        .project(project_id)
        .with_context(|| format!("no project with id {project_id}"))?;
    let dates = store.stored_dates()?;
    let tasks = |section: Option<Id>| -> Vec<Value> {
        store
            .root_items(project_id, section, true)
            .into_iter()
            .map(|i| task_value(store, i, &dates))
            .collect()
    };
    let sections: Vec<Value> = store
        .sections_of(project_id)
        .into_iter()
        .map(|s| json!({ "name": s.name, "tasks": tasks(Some(s.id)) }))
        .collect();
    Ok(canonical_json(&json!({
        "kind": SnapshotKind::Project.as_str(),
        "schema": SNAPSHOT_SCHEMA,
        "taken_at": format_taken_at(taken_at),
        "project": {
            "name": project.name,
            "description": project.description,
            "sections": sections,
            "tasks": tasks(None),
        },
    })))
}

/// UTC, RFC 3339, whole seconds: `2026-11-19T14:01:55Z`.
fn format_taken_at(t: DateTime<Utc>) -> String {
    t.format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

/// A task and its sub-tasks (recursively, in display order). Ids, colours,
/// order indices and UI state (pinned, collapsed) are left out.
fn task_value(store: &Store, item: &Item, dates: &StoredDates) -> Value {
    let (due, deadline) = dates.get(&item.id).cloned().unwrap_or_default();
    let mut labels: Vec<&str> = item
        .labels
        .iter()
        .filter_map(|id| store.label(*id))
        .map(|l| l.name.as_str())
        .collect();
    labels.sort_unstable();
    // TODO(§11.2): v1 lists attachments by file name only. Decide whether to
    // add the SHA-256 of each file's contents before the format is frozen.
    let attachments: Vec<Value> = store
        .attachments_of(item.id)
        .into_iter()
        .map(|a| json!({ "name": file_name(&a.path) }))
        .collect();
    let subtasks: Vec<Value> = store
        .children(item.id)
        .into_iter()
        .map(|c| task_value(store, c, dates))
        .collect();
    json!({
        "added_at": item.added_at,
        "attachments": attachments,
        "checked": item.checked,
        "completed_at": item.completed_at,
        "content": item.content,
        "deadline": deadline,
        "description": item.description,
        "due": due,
        "labels": labels,
        "priority": item.priority,
        "subtasks": subtasks,
    })
}

/// Last path component, splitting on both `/` and `\` so a snapshot doesn't
/// depend on the OS that took it.
fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// Compact JSON with object keys sorted (by UTF-8 bytes) at every level.
/// Sorted explicitly, so it holds even if serde_json's `preserve_order`
/// feature gets enabled somewhere in the dependency tree.
pub(crate) fn canonical_json(v: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    write_canonical(v, &mut out);
    out
}

fn write_canonical(v: &Value, out: &mut Vec<u8>) {
    match v {
        Value::Object(map) => {
            let mut entries: Vec<(&String, &Value)> = map.iter().collect();
            entries.sort_by(|a, b| a.0.cmp(b.0));
            out.push(b'{');
            for (n, (k, v)) in entries.into_iter().enumerate() {
                if n > 0 {
                    out.push(b',');
                }
                write_json_string(k, out);
                out.push(b':');
                write_canonical(v, out);
            }
            out.push(b'}');
        }
        Value::Array(items) => {
            out.push(b'[');
            for (n, v) in items.iter().enumerate() {
                if n > 0 {
                    out.push(b',');
                }
                write_canonical(v, out);
            }
            out.push(b']');
        }
        Value::String(s) => write_json_string(s, out),
        // null, booleans and numbers have a single compact form.
        Value::Null | Value::Bool(_) | Value::Number(_) => {
            out.extend_from_slice(v.to_string().as_bytes());
        }
    }
}

fn write_json_string(s: &str, out: &mut Vec<u8>) {
    out.extend_from_slice(Value::from(s).to_string().as_bytes());
}

// ----- records -------------------------------------------------------------

/// A stored notarization that hasn't been sent yet.
#[derive(Clone, Debug)]
pub struct PendingNotarization {
    pub id: Id,
    pub commitment: [u8; 32],
}

/// Take a snapshot, pick a salt, compute the commitment and store it all as
/// a `pending` notarization for the default network, with no contract yet.
/// Nothing is sent anywhere.
#[cfg(test)]
pub fn prepare(store: &mut Store, target: Target) -> Result<PendingNotarization> {
    prepare_on(store, target, DEFAULT_NETWORK, "")
}

/// [`prepare`] for a given network and notary contract address (hex).
pub fn prepare_on(
    store: &mut Store,
    target: Target,
    network: &str,
    contract_address: &str,
) -> Result<PendingNotarization> {
    let snapshot = snapshot(store, target)?;
    let salt = new_salt()?;
    let commitment = commitment(&salt, &digest(&snapshot));
    let (item_id, project_id) = match target {
        Target::Task(id) => (Some(id), None),
        Target::Project(id) => (None, Some(id)),
    };
    let id = store.add_notarization(NewNotarization {
        item_id,
        project_id,
        snapshot: &snapshot,
        salt: &salt,
        commitment: &commitment,
        network,
        contract_address,
    })?;
    Ok(PendingNotarization { id, commitment })
}

/// Whether the task or project now differs from what notarization `n`
/// froze (`taken_at` aside). `None` when it can't tell: the item is gone, or
/// the snapshot isn't a v1 snapshot of it.
pub fn changed_since(store: &Store, n: &Notarization) -> Option<bool> {
    let (target, key) = match (n.item_id, n.project_id) {
        (Some(id), _) => (Target::Task(id), "task"),
        (None, Some(id)) => (Target::Project(id), "project"),
        (None, None) => return None,
    };
    let then: Value = serde_json::from_slice(&n.snapshot).ok()?;
    if then.get("schema").and_then(Value::as_str) != Some(SNAPSHOT_SCHEMA) {
        return None;
    }
    let now: Value = serde_json::from_slice(&snapshot(store, target).ok()?).ok()?;
    Some(then.get(key)? != now.get(key)?)
}

/// The task content or project name a snapshot froze.
pub fn snapshot_title(snapshot: &[u8]) -> Option<String> {
    let v: Value = serde_json::from_slice(snapshot).ok()?;
    if v.get("schema").and_then(Value::as_str) == Some(crate::habit_seal::SEAL_SCHEMA) {
        return crate::habit_seal::index_title(&v);
    }
    v.pointer("/task/content")
        .or_else(|| v.pointer("/project/name"))
        .and_then(Value::as_str)
        .map(str::to_string)
}

// ----- proof file ----------------------------------------------------------

const PROOF_README: &str = "To check this proof by hand: (1) base64-decode \"snapshot\" and take its SHA-256: that is the digest. \
(2) Take the SHA-256 of the 96 bytes salt, domain (UTF-8, zero-padded to 32 bytes) and digest, in that order. \
It must equal \"commitment\". (3) Check with the public Midnight indexer that transaction \"tx_hash\" on \"network\" \
recorded this commitment in contract \"contract\". The block's time is when it was recorded.";

/// A `.metis-proof.json` file (§6). Hex and base64 fields stay strings here
/// so `verify_offline` can say exactly what is wrong with them.
///
/// The network fields are left out until the notarization has a transaction
/// (always, in phase N0); verification then reports "not yet submitted".
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProofFile {
    pub format: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tx_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_height: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_time_ms: Option<i64>,
    /// Hex, 32 bytes.
    pub salt: String,
    pub domain: String,
    /// Hex, 32 bytes.
    pub commitment: String,
    /// Standard base64 of the exact canonical snapshot bytes.
    pub snapshot: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub readme: Option<String>,
    /// One habit's opening, when the snapshot is a habit seal's index
    /// (`habit_seal.rs`). Older versions ignore it and verify the seal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub habit: Option<crate::habit_seal::HabitOpening>,
}

impl ProofFile {
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        serde_json::from_slice(bytes).context("not a Metis proof file")
    }
}

/// The proof file for a stored notarization.
pub fn export_proof(n: &Notarization) -> ProofFile {
    let on_chain = n.tx_hash.is_some();
    let tx = |v: Option<String>| v.filter(|_| on_chain);
    ProofFile {
        format: PROOF_FORMAT.to_string(),
        network: tx(Some(n.network.clone())),
        contract: tx(Some(n.contract_address.clone()).filter(|c| !c.is_empty())),
        tx_hash: n.tx_hash.clone(),
        block_height: n.block_height.filter(|_| on_chain),
        block_time_ms: n.block_time_ms.filter(|_| on_chain),
        salt: to_hex(&n.salt),
        domain: DOMAIN_STR.to_string(),
        commitment: to_hex(&n.commitment),
        snapshot: to_base64(&n.snapshot),
        readme: Some(PROOF_README.to_string()),
        habit: None,
    }
}

/// What an offline check established.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerifiedSnapshot {
    pub kind: SnapshotKind,
    /// Task content or project name.
    pub title: String,
    pub commitment: [u8; 32],
}

/// Check that the snapshot and salt open the commitment, and that the file
/// is a v1 proof of a v1 snapshot. Doesn't look at the chain.
pub fn verify_offline(proof: &ProofFile) -> Result<VerifiedSnapshot> {
    if proof.format != PROOF_FORMAT {
        bail!(
            "unsupported proof format {:?} (expected {PROOF_FORMAT:?})",
            proof.format
        );
    }
    if proof.domain != DOMAIN_STR {
        bail!(
            "unsupported domain {:?} (expected {DOMAIN_STR:?})",
            proof.domain
        );
    }
    let salt = from_hex32(&proof.salt).context("bad salt")?;
    let expected = from_hex32(&proof.commitment).context("bad commitment")?;
    let snapshot = from_base64(&proof.snapshot).context("bad snapshot")?;
    if commitment(&salt, &digest(&snapshot)) != expected {
        bail!("snapshot and salt don't match the commitment: the file was changed or is damaged");
    }

    let json: Value = serde_json::from_slice(&snapshot).context("snapshot is not valid JSON")?;
    let schema = json.get("schema").and_then(Value::as_str);
    if schema == Some(crate::habit_seal::SEAL_SCHEMA) {
        let (kind, title) = match &proof.habit {
            Some(o) => {
                let h = crate::habit_seal::verify_opening(&json, o)?;
                let week = chrono::NaiveDate::parse_from_str(&h.week_start, "%Y-%m-%d")
                    .map(|d| d.format("%b %-d, %Y").to_string())
                    .unwrap_or(h.week_start.clone());
                (
                    SnapshotKind::HabitWeek,
                    format!(
                        "{}, week of {week}: {}/{} days{}",
                        h.name,
                        h.ticks,
                        h.target,
                        if h.met { ", target met" } else { "" }
                    ),
                )
            }
            None => (
                SnapshotKind::HabitSeal,
                crate::habit_seal::index_title(&json).context("habit seal without a week")?,
            ),
        };
        return Ok(VerifiedSnapshot { kind, title, commitment: expected });
    }
    if proof.habit.is_some() {
        bail!("a habit opening on a snapshot that isn't a habit seal");
    }
    if schema != Some(SNAPSHOT_SCHEMA) {
        bail!("unsupported snapshot schema {schema:?} (expected {SNAPSHOT_SCHEMA:?})");
    }
    let (kind, title) = match json.get("kind").and_then(Value::as_str) {
        Some("task") => (SnapshotKind::Task, json.pointer("/task/content")),
        Some("project") => (SnapshotKind::Project, json.pointer("/project/name")),
        other => bail!("unknown snapshot kind {other:?}"),
    };
    let title = title
        .and_then(Value::as_str)
        .with_context(|| format!("{} snapshot without a title", kind.as_str()))?;
    Ok(VerifiedSnapshot {
        kind,
        title: title.to_string(),
        commitment: expected,
    })
}

// ----- encodings -----------------------------------------------------------

pub(crate) fn to_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    bytes
        .iter()
        .flat_map(|b| [DIGITS[usize::from(b >> 4)], DIGITS[usize::from(b & 0xf)]])
        .map(char::from)
        .collect()
}

pub(crate) fn from_hex(s: &str) -> Result<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        bail!("odd number of hex digits");
    }
    let nibble = |c: u8| -> Result<u8> {
        Ok(match c {
            b'0'..=b'9' => c - b'0',
            b'a'..=b'f' => c - b'a' + 10,
            b'A'..=b'F' => c - b'A' + 10,
            _ => bail!("invalid hex digit {:?}", char::from(c)),
        })
    };
    s.as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&[hi, lo]| Ok((nibble(hi)? << 4) | nibble(lo)?))
        .collect()
}

/// Exactly 32 bytes (64 hex digits).
pub(crate) fn from_hex32(s: &str) -> Result<[u8; 32]> {
    let bytes = from_hex(s)?;
    let len = bytes.len();
    bytes
        .try_into()
        .map_err(|_| anyhow::anyhow!("expected 32 bytes (64 hex digits), got {len}"))
}

pub(crate) fn to_base64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

pub(crate) fn from_base64(s: &str) -> Result<Vec<u8>> {
    base64::engine::general_purpose::STANDARD
        .decode(s)
        .context("invalid base64")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{NewItem, NotarizationStatus, NotarizationTx};
    use chrono::TimeZone as _;
    use rusqlite::{Connection, params};

    fn store() -> Store {
        Store::open(Connection::open_in_memory().unwrap()).unwrap()
    }

    fn at() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 11, 19, 14, 1, 55).unwrap()
    }

    /// A task with labels, a due date, attachments and a completed sub-task,
    /// with fixed timestamps.
    fn sample_task(s: &mut Store, project: Id) -> (Id, Id) {
        let zeta = s.add_label("zeta").unwrap();
        let alpha = s.add_label("alpha").unwrap();
        let task = s
            .add_item(NewItem {
                priority: 1,
                due: chrono::NaiveDate::from_ymd_opt(2026, 11, 30),
                labels: &[zeta, alpha],
                ..NewItem::new(project, "Ship v1")
            })
            .unwrap();
        let sub = s
            .add_item(NewItem {
                parent_id: Some(task),
                ..NewItem::new(project, "Write notes")
            })
            .unwrap();
        let mut item = s.item(task).unwrap().clone();
        item.description = "Final checks".into();
        s.update_item(&item).unwrap();
        s.add_attachment(task, "/home/me/plan.pdf").unwrap();
        s.add_attachment(task, r"C:\docs\spec.txt").unwrap();
        s.conn
            .execute("UPDATE items SET added_at='2026-11-01T09:00:00'", [])
            .unwrap();
        s.conn
            .execute(
                "UPDATE items SET checked=1, completed_at='2026-11-02T10:00:00' WHERE id=?1",
                params![sub],
            )
            .unwrap();
        s.reload().unwrap();
        (task, sub)
    }

    #[test]
    fn golden_vector() {
        assert_eq!(
            to_hex(&DOMAIN),
            "6d657469733a6e6f746172793a76310000000000000000000000000000000000"
        );
        let salt: [u8; 32] = std::array::from_fn(|i| i as u8);
        let d = digest(b"metis");
        assert_eq!(
            to_hex(&d),
            "2c7b1ebe11c52677a549978a2a0c3d5d0dde477f4ce3b56a4d738d5dcc14d117"
        );
        assert_eq!(
            to_hex(&commitment(&salt, &d)),
            "ba5e69012d9b5dfb8396639c914a889a462830ae81a2afd8cbe1aaef5726e06c"
        );
    }

    #[test]
    fn canonical_json_sorts_keys_everywhere_and_is_compact() {
        let v = json!({"b": 1, "a": {"d": [2, {"z": null, "y": true}], "c": "é\"\n"}});
        assert_eq!(
            String::from_utf8(canonical_json(&v)).unwrap(),
            r#"{"a":{"c":"é\"\n","d":[2,{"y":true,"z":null}]},"b":1}"#
        );
    }

    #[test]
    fn task_snapshot_is_canonical() {
        let mut s = store();
        let inbox = s.inbox_id();
        let (task, _) = sample_task(&mut s, inbox);
        let bytes = snapshot_task_at(&s, task, at()).unwrap();
        assert_eq!(
            String::from_utf8(bytes.clone()).unwrap(),
            concat!(
                r#"{"kind":"task","schema":"metis.snapshot.v1","taken_at":"2026-11-19T14:01:55Z","task":{"#,
                r#""added_at":"2026-11-01T09:00:00","attachments":[{"name":"plan.pdf"},{"name":"spec.txt"}],"#,
                r#""checked":false,"completed_at":null,"content":"Ship v1","deadline":null,"#,
                r#""description":"Final checks","due":"2026-11-30","labels":["alpha","zeta"],"priority":1,"#,
                r#""subtasks":[{"added_at":"2026-11-01T09:00:00","attachments":[],"checked":true,"#,
                r#""completed_at":"2026-11-02T10:00:00","content":"Write notes","deadline":null,"#,
                r#""description":"","due":null,"labels":[],"priority":4,"subtasks":[]}]}}"#
            )
        );
        // Same data, same time: same bytes. An edit changes them.
        assert_eq!(snapshot_task_at(&s, task, at()).unwrap(), bytes);
        let mut item = s.item(task).unwrap().clone();
        item.content = "Ship v2".into();
        s.update_item(&item).unwrap();
        assert_ne!(snapshot_task_at(&s, task, at()).unwrap(), bytes);
    }

    #[test]
    fn dates_are_taken_as_stored() {
        let mut s = store();
        let inbox = s.inbox_id();
        let id = s.add_item(NewItem::new(inbox, "t")).unwrap();
        s.conn
            .execute(
                "UPDATE items SET due='2026-11-30T09:15', deadline='2026-12-01' WHERE id=?1",
                [id],
            )
            .unwrap();
        s.reload().unwrap();
        let v: Value = serde_json::from_slice(&snapshot_task_at(&s, id, at()).unwrap()).unwrap();
        assert_eq!(v["task"]["due"], "2026-11-30T09:15");
        assert_eq!(v["task"]["deadline"], "2026-12-01");
    }

    #[test]
    fn project_snapshot_has_sections_and_all_tasks() {
        let mut s = store();
        let p = s.add_project("Launch", "🚀", "red").unwrap();
        let sec = s.add_section(p, "Later").unwrap();
        sample_task(&mut s, p);
        let done = s.add_item(NewItem::new(p, "Done already")).unwrap();
        s.set_checked(done, true).unwrap();
        let in_sec_id = s.add_item(NewItem::new(p, "In section")).unwrap();
        let mut in_sec = s.item(in_sec_id).unwrap().clone();
        in_sec.section_id = Some(sec);
        s.update_item(&in_sec).unwrap();

        let bytes = snapshot_project_at(&s, p, at()).unwrap();
        let text = String::from_utf8(bytes.clone()).unwrap();
        assert!(text.starts_with(r#"{"kind":"project","project":{"description":"","name":"Launch","sections":[{"name":"Later","tasks":[{"#));
        assert!(
            text.ends_with(r#""schema":"metis.snapshot.v1","taken_at":"2026-11-19T14:01:55Z"}"#)
        );
        let v: Value = serde_json::from_slice(&bytes).unwrap();
        let roots: Vec<&str> = v["project"]["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["content"].as_str().unwrap())
            .collect();
        assert_eq!(roots, ["Ship v1", "Done already"]);
        assert_eq!(
            v["project"]["tasks"][0]["subtasks"][0]["content"],
            "Write notes"
        );
        assert_eq!(
            v["project"]["sections"][0]["tasks"][0]["content"],
            "In section"
        );
        // No ids, colours, emoji or order indices anywhere.
        for leaked in ["\"id\"", "color", "emoji", "child_order", "pinned", "red"] {
            assert!(!text.contains(leaked), "snapshot leaks {leaked}");
        }
        assert!(snapshot_project_at(&s, 9999, at()).is_err());
        assert!(snapshot_task_at(&s, 9999, at()).is_err());
    }

    #[test]
    fn salts_are_random() {
        assert_ne!(new_salt().unwrap(), new_salt().unwrap());
    }

    #[test]
    fn prepare_export_and_verify() {
        let mut s = store();
        let inbox = s.inbox_id();
        let (task, _) = sample_task(&mut s, inbox);
        let pending = prepare(&mut s, Target::Task(task)).unwrap();
        let n = s.notarization(pending.id).unwrap().clone();
        assert_eq!(n.status, NotarizationStatus::Pending);
        assert_eq!(n.item_id, Some(task));
        assert_eq!(n.commitment, pending.commitment);
        assert_eq!(n.commitment, commitment(&n.salt, &digest(&n.snapshot)));
        assert_eq!(s.notarizations_of_item(task).len(), 1);

        // Not on-chain yet: no network fields in the file.
        let file = serde_json::to_vec(&export_proof(&n)).unwrap();
        let raw: Value = serde_json::from_slice(&file).unwrap();
        for key in [
            "network",
            "contract",
            "tx_hash",
            "block_height",
            "block_time_ms",
        ] {
            assert!(raw.get(key).is_none(), "{key} present in a pending proof");
        }
        let proof = ProofFile::parse(&file).unwrap();
        assert!(proof.tx_hash.is_none());
        let ok = verify_offline(&proof).unwrap();
        assert_eq!(ok.kind, SnapshotKind::Task);
        assert_eq!(ok.title, "Ship v1");
        assert_eq!(ok.commitment, n.commitment);

        let project = prepare(&mut s, Target::Project(inbox)).unwrap();
        assert_eq!(s.notarizations_of_project(inbox).len(), 1);
        let n = s.notarization(project.id).unwrap();
        let ok = verify_offline(&export_proof(n)).unwrap();
        assert_eq!(
            (ok.kind, ok.title.as_str()),
            (SnapshotKind::Project, "Inbox")
        );
    }

    #[test]
    fn confirmed_proof_carries_the_transaction() {
        let mut s = store();
        let inbox = s.inbox_id();
        let task = s.add_item(NewItem::new(inbox, "t")).unwrap();
        let id = prepare(&mut s, Target::Task(task)).unwrap().id;
        let tx = NotarizationTx {
            tx_hash: Some("ab".repeat(32)),
            block_height: Some(174_001),
            block_time_ms: Some(1_795_059_852_000),
        };
        s.update_notarization(id, NotarizationStatus::Confirmed, &tx, None)
            .unwrap();
        assert!(
            s.update_notarization(9999, NotarizationStatus::Failed, &tx, Some("x"))
                .is_err()
        );
        let n = s.notarization(id).unwrap();
        assert_eq!(n.status, NotarizationStatus::Confirmed);
        let proof = export_proof(n);
        assert_eq!(proof.network.as_deref(), Some(DEFAULT_NETWORK));
        assert_eq!(proof.block_height, Some(174_001));
        assert_eq!(proof.contract, None, "no contract known yet");
        let back = ProofFile::parse(&serde_json::to_vec(&proof).unwrap()).unwrap();
        assert_eq!(back, proof);
        assert!(verify_offline(&back).is_ok());
    }

    #[test]
    fn deleting_the_task_keeps_its_notarization() {
        let mut s = store();
        let inbox = s.inbox_id();
        let task = s.add_item(NewItem::new(inbox, "t")).unwrap();
        let id = prepare(&mut s, Target::Task(task)).unwrap().id;
        s.delete_item(task).unwrap();
        let n = s.notarization(id).unwrap();
        assert_eq!(n.item_id, None);
        assert!(verify_offline(&export_proof(n)).is_ok());
        // "Delete everything" (also used by restoring another app's backup) keeps them too.
        s.clear_all().unwrap();
        assert!(s.notarization(id).is_some());
    }

    #[test]
    fn changed_since_compares_content_not_time() {
        let mut s = store();
        let inbox = s.inbox_id();
        let (task, sub) = sample_task(&mut s, inbox);
        let id = prepare(&mut s, Target::Task(task)).unwrap().id;
        let n = s.notarization(id).unwrap().clone();
        assert_eq!(snapshot_title(&n.snapshot).as_deref(), Some("Ship v1"));
        assert_eq!(
            changed_since(&s, &n),
            Some(false),
            "a later taken_at isn't a change"
        );
        // A sub-task change counts.
        s.set_checked(sub, false).unwrap();
        assert_eq!(changed_since(&s, &n), Some(true));
        // Deleted: can't tell.
        s.delete_item(task).unwrap();
        let n = s.notarization(id).unwrap().clone();
        assert_eq!(changed_since(&s, &n), None);

        let project = s.add_project("Launch", "", "blue").unwrap();
        let pid = prepare(&mut s, Target::Project(project)).unwrap().id;
        let p = s.notarization(pid).unwrap().clone();
        assert_eq!(snapshot_title(&p.snapshot).as_deref(), Some("Launch"));
        assert_eq!(changed_since(&s, &p), Some(false));
        s.add_item(NewItem::new(project, "New task")).unwrap();
        assert_eq!(changed_since(&s, &p), Some(true));
    }

    /// A valid pending proof to tamper with.
    fn valid_proof() -> ProofFile {
        let mut s = store();
        let inbox = s.inbox_id();
        let task = s.add_item(NewItem::new(inbox, "Pay rent")).unwrap();
        let id = prepare(&mut s, Target::Task(task)).unwrap().id;
        export_proof(s.notarization(id).unwrap())
    }

    fn err(proof: &ProofFile) -> String {
        format!("{:#}", verify_offline(proof).unwrap_err())
    }

    #[test]
    fn verify_rejects_tampering() {
        let good = valid_proof();
        assert!(verify_offline(&good).is_ok());

        let mut p = good.clone();
        let mut snap = from_base64(&p.snapshot).unwrap();
        snap.extend_from_slice(b" ");
        p.snapshot = to_base64(&snap);
        assert!(err(&p).contains("don't match the commitment"));

        let mut p = good.clone();
        p.salt = to_hex(&[7u8; 32]);
        assert!(err(&p).contains("don't match the commitment"));

        let mut p = good.clone();
        p.commitment = to_hex(&[0u8; 32]);
        assert!(err(&p).contains("don't match the commitment"));
    }

    #[test]
    fn verify_rejects_bad_encodings() {
        let good = valid_proof();
        let mut p = good.clone();
        p.salt = "zz".repeat(32);
        assert_eq!(err(&p), "bad salt: invalid hex digit 'z'");
        let mut p = good.clone();
        p.salt.pop();
        assert_eq!(err(&p), "bad salt: odd number of hex digits");
        let mut p = good.clone();
        p.commitment = "abcd".into();
        assert_eq!(
            err(&p),
            "bad commitment: expected 32 bytes (64 hex digits), got 2"
        );
        let mut p = good.clone();
        p.snapshot = "not base64!".into();
        assert!(err(&p).starts_with("bad snapshot: invalid base64"));
    }

    #[test]
    fn verify_rejects_wrong_versions() {
        let good = valid_proof();
        let mut p = good.clone();
        p.format = "metis.proof.v2".into();
        assert!(err(&p).starts_with("unsupported proof format \"metis.proof.v2\""));
        let mut p = good.clone();
        p.domain = "metis:notary:v2".into();
        assert!(err(&p).starts_with("unsupported domain"));
    }

    /// A self-consistent proof of arbitrary snapshot bytes.
    fn proof_of(snapshot: &[u8]) -> ProofFile {
        let salt = [9u8; 32];
        ProofFile {
            salt: to_hex(&salt),
            commitment: to_hex(&commitment(&salt, &digest(snapshot))),
            snapshot: to_base64(snapshot),
            ..valid_proof()
        }
    }

    #[test]
    fn verify_rejects_bad_snapshots() {
        assert!(err(&proof_of(b"not json")).starts_with("snapshot is not valid JSON"));
        assert!(
            err(&proof_of(
                br#"{"kind":"task","schema":"metis.snapshot.v2","task":{"content":"x"}}"#
            ))
            .starts_with("unsupported snapshot schema")
        );
        assert!(
            err(&proof_of(
                br#"{"kind":"label","schema":"metis.snapshot.v1"}"#
            ))
            .starts_with("unknown snapshot kind")
        );
        assert_eq!(
            err(&proof_of(
                br#"{"kind":"task","schema":"metis.snapshot.v1","task":{}}"#
            )),
            "task snapshot without a title"
        );
    }

    #[test]
    fn parse_rejects_other_files() {
        assert!(ProofFile::parse(b"{}").is_err());
        assert!(ProofFile::parse(b"hello").is_err());
    }

    #[test]
    fn hex_round_trips() {
        let bytes: Vec<u8> = (0..=255).collect();
        assert_eq!(from_hex(&to_hex(&bytes)).unwrap(), bytes);
        assert_eq!(from_hex("ABcd").unwrap(), [0xab, 0xcd]);
    }
}
