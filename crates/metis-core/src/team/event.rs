//! Team events (`docs/TEAMS.md` §5): the signed, encrypted unit everything a
//! team shares travels in.
//!
//! The wire form is canonical JSON (keys sorted, no spaces). The signature
//! covers every field except itself; the id is the hash of the full bytes.
//! Bodies are encrypted with a team key (or an invite key for join requests),
//! with the header as associated data, so a body can't be moved under
//! another header. `key.epoch` bodies are plain: they only carry keys that
//! are already encrypted per recipient.

use anyhow::{Context as _, Result, anyhow, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::crypto::{self, from_b64, from_hex_n, hash, to_b64, to_hex};
use super::identity::{IdentityId, KeyGeneration, KeyLog, verify_signature};
use crate::notary::canonical_json;

pub const FORMAT_VERSION: u64 = 1;
pub type EventId = [u8; 32];
pub const ZERO: [u8; 32] = [0u8; 32];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Author {
    Id(IdentityId),
    /// Anonymous mode (`docs/TEAMS.md` §4.3): accepted only when the id is
    /// anchored with a membership proof.
    Anon,
}

impl Author {
    fn to_json(self) -> Value {
        match self {
            Author::Id(id) => Value::from(to_hex(&id)),
            Author::Anon => Value::from("anon"),
        }
    }

    fn from_json(v: &Value) -> Result<Self> {
        match v.as_str() {
            Some("anon") => Ok(Author::Anon),
            Some(s) => Ok(Author::Id(from_hex_n(s)?)),
            None => bail!("missing author"),
        }
    }

    pub fn id(self) -> Option<IdentityId> {
        match self {
            Author::Id(id) => Some(id),
            Author::Anon => None,
        }
    }
}

/// Which key encrypts the body.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Enc {
    /// A team key, named by its 8-byte id (two co-leads may make keys for the
    /// same epoch at once; the id tells them apart).
    Team([u8; 8]),
    /// An invite key (join requests, before the joiner has a team key).
    Invite([u8; 16]),
    Plain,
}

impl Enc {
    fn to_json(self) -> Value {
        Value::from(match self {
            Enc::Team(id) => format!("team:{}", to_hex(&id)),
            Enc::Invite(id) => format!("invite:{}", to_hex(&id)),
            Enc::Plain => "plain".into(),
        })
    }

    fn from_json(v: &Value) -> Result<Self> {
        let s = v.as_str().ok_or_else(|| anyhow!("missing enc"))?;
        if s == "plain" {
            Ok(Enc::Plain)
        } else if let Some(h) = s.strip_prefix("team:") {
            Ok(Enc::Team(from_hex_n(h)?))
        } else if let Some(h) = s.strip_prefix("invite:") {
            Ok(Enc::Invite(from_hex_n(h)?))
        } else {
            bail!("unknown enc {s:?}")
        }
    }
}

/// A team key of one epoch.
#[derive(Clone, PartialEq, Eq)]
pub struct TeamKey {
    pub epoch: u32,
    pub key: [u8; 32],
}

impl std::fmt::Debug for TeamKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "TeamKey(epoch {}, {})", self.epoch, to_hex(&self.id()))
    }
}

impl TeamKey {
    pub fn generate(epoch: u32) -> Result<Self> {
        Ok(Self {
            epoch,
            key: crypto::random32()?,
        })
    }

    pub fn id(&self) -> [u8; 8] {
        let h = hash("team-key-id", &[&self.epoch.to_be_bytes(), &self.key]);
        h[..8].try_into().expect("8 bytes")
    }
}

/// The secret in an invite. Whoever has it can send a join request the
/// leads can read; joining still needs a lead to certify (or add) them.
#[derive(Clone, PartialEq, Eq)]
pub struct InviteSecret(pub [u8; 32]);

impl InviteSecret {
    pub fn generate() -> Result<Self> {
        Ok(Self(crypto::random32()?))
    }

    pub fn id(&self) -> [u8; 16] {
        hash("invite-id", &[&self.0])[..16]
            .try_into()
            .expect("16 bytes")
    }

    pub fn key(&self) -> [u8; 32] {
        hash("invite-key", &[&self.0])
    }
}

/// A task as the leads define it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskDef {
    pub title: String,
    #[serde(default)]
    pub description: String,
    /// 1 (highest) – 4 (none).
    #[serde(default = "default_priority")]
    pub priority: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deadline: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
}

fn default_priority() -> u8 {
    4
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    InProgress,
    Blocked,
    Done,
    Reopened,
}

/// A person's ids in a team contract (hex).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChainIds {
    pub id: String,
    pub next: String,
}

/// One recipient's copy of a team key, encrypted to their exchange key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wrap {
    /// Recipient identity id (hex).
    pub to: String,
    /// The recipient's key generation whose exchange key was used.
    pub r#gen: u32,
    /// Ephemeral X25519 public key (hex).
    pub eph: String,
    pub nonce: String,
    pub ct: String,
}

/// Decrypted event content.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum Body {
    /// The author's display name; their key log is in the header. Every
    /// author's first event in a team.
    #[serde(rename = "identity")]
    Identity {
        name: String,
        /// On-chain member list mode (`docs/TEAMS.md` §4.2): the joiner's
        /// member id and next commitment for this team's contract.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        chain: Option<ChainIds>,
    },
    /// The author replaced their key (the new generation signs this event;
    /// the rotation itself is in the header's key log). Events signed with an
    /// older generation after `last_good_seq` are rejected, and so are ones up
    /// to it that aren't ancestors of `last_good_id`.
    #[serde(rename = "key.rotate")]
    KeyRotate {
        last_good_seq: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        last_good_id: Option<String>,
    },
    /// A team key for `epoch`, wrapped for each recipient (plain body).
    #[serde(rename = "key.epoch")]
    KeyEpoch {
        epoch: u32,
        key_id: String,
        wraps: Vec<Wrap>,
    },
    #[serde(rename = "member.certify")]
    MemberCertify { member: String, name: String },
    #[serde(rename = "member.revoke")]
    MemberRevoke {
        member: String,
        last_seq: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    #[serde(rename = "policy.propose")]
    PolicyPropose {
        /// `policy` or `prune` or `remove_inactive`.
        what: String,
        /// The proposed bytes (base64): the new policy, or the request.
        bytes: String,
    },
    #[serde(rename = "policy.reject")]
    PolicyReject { hash: String, reason: String },
    #[serde(rename = "task.publish")]
    TaskPublish { task: String, def: TaskDef },
    #[serde(rename = "task.edit")]
    TaskEdit { task: String, def: TaskDef },
    #[serde(rename = "task.remove")]
    TaskRemove { task: String },
    #[serde(rename = "task.commit")]
    TaskCommit { task: String },
    #[serde(rename = "task.release")]
    TaskRelease { task: String },
    #[serde(rename = "task.status")]
    TaskStatusChange {
        task: String,
        status: TaskStatus,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    #[serde(rename = "comment")]
    Comment {
        task: String,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reply_to: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        replaces: Option<String>,
    },
    #[serde(rename = "attachment")]
    Attachment {
        task: String,
        name: String,
        size: u64,
        /// SHA-256 of the plaintext (hex).
        sha256: String,
        /// Id of the encrypted blob on the carrier (hex).
        blob: String,
    },
    #[serde(rename = "notarized")]
    Notarized { task: String, proof: Value },
    /// A member offers to become a lead: their chain id and next commitment
    /// for this team's contract (computed with their recovery phrase).
    #[serde(rename = "lead.offer")]
    LeadOffer { chain_id: String, next: String },
    /// Receipts for a batch the fee payer anchored (`docs/TEAMS.md` §6.3).
    /// Anyone checks them against the contract; posting one proves nothing
    /// by itself.
    /// A member asks the fee payer to pay for a contract call they built and
    /// proved (`docs/TEAMS.md` §3.5): the sealed transaction, base64.
    #[serde(rename = "fee.request")]
    FeeRequest { what: String, tx: String },
    /// The payer's answer to a `fee.request` (its event id, hex).
    #[serde(rename = "fee.done")]
    FeeDone {
        request: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tx_hash: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    #[serde(rename = "anchor.receipts")]
    AnchorReceipts {
        tx_hash: String,
        block_height: i64,
        block_time_ms: i64,
        receipts: Vec<super::anchor::Receipt>,
    },
    /// A member shares one week of a habit (`docs/HABITS.md` §9.3). `habit`
    /// is the habit's share id; days stay private, only the count travels.
    #[serde(rename = "habit.week")]
    HabitWeek {
        habit: String,
        name: String,
        week_start: String,
        ticks: u8,
        target: u8,
    },
    /// Another member vouches for (or doubts) a shared week. `week` is the
    /// `habit.week` event's id (hex).
    #[serde(rename = "habit.vouch")]
    HabitVouch { week: String, met: bool },
}

impl Body {
    pub fn kind(&self) -> &'static str {
        match self {
            Body::Identity { .. } => "identity",
            Body::KeyRotate { .. } => "key.rotate",
            Body::KeyEpoch { .. } => "key.epoch",
            Body::MemberCertify { .. } => "member.certify",
            Body::MemberRevoke { .. } => "member.revoke",
            Body::PolicyPropose { .. } => "policy.propose",
            Body::PolicyReject { .. } => "policy.reject",
            Body::TaskPublish { .. } => "task.publish",
            Body::TaskEdit { .. } => "task.edit",
            Body::TaskRemove { .. } => "task.remove",
            Body::TaskCommit { .. } => "task.commit",
            Body::TaskRelease { .. } => "task.release",
            Body::TaskStatusChange { .. } => "task.status",
            Body::Comment { .. } => "comment",
            Body::Attachment { .. } => "attachment",
            Body::Notarized { .. } => "notarized",
            Body::LeadOffer { .. } => "lead.offer",
            Body::AnchorReceipts { .. } => "anchor.receipts",
            Body::FeeRequest { .. } => "fee.request",
            Body::FeeDone { .. } => "fee.done",
            Body::HabitWeek { .. } => "habit.week",
            Body::HabitVouch { .. } => "habit.vouch",
        }
    }

    /// Kinds only a lead may write.
    pub fn lead_only(&self) -> bool {
        matches!(
            self,
            Body::KeyEpoch { .. }
                | Body::MemberCertify { .. }
                | Body::MemberRevoke { .. }
                | Body::PolicyPropose { .. }
                | Body::PolicyReject { .. }
                | Body::TaskPublish { .. }
                | Body::TaskEdit { .. }
                | Body::TaskRemove { .. }
        )
    }

    /// The task this event is about, if any.
    pub fn task(&self) -> Option<&str> {
        match self {
            Body::TaskPublish { task, .. }
            | Body::TaskEdit { task, .. }
            | Body::TaskRemove { task }
            | Body::TaskCommit { task }
            | Body::TaskRelease { task }
            | Body::TaskStatusChange { task, .. }
            | Body::Comment { task, .. }
            | Body::Attachment { task, .. }
            | Body::Notarized { task, .. } => Some(task),
            _ => None,
        }
    }
}

/// A signed event, as it travels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub team: String,
    pub epoch: u32,
    pub author: Author,
    pub key_gen: u32,
    pub seq: u64,
    pub prev: EventId,
    pub time: String,
    pub enc: Enc,
    pub nonce: [u8; 24],
    pub body: Vec<u8>,
    /// On `identity` and `key.rotate` events: the author's key log.
    pub key_log: Option<KeyLog>,
    pub sig: [u8; 64],
}

/// The key to encrypt a new event's body with.
pub enum Sealing<'a> {
    Team(&'a TeamKey),
    Invite(&'a InviteSecret),
    Plain,
}

/// What an event needs before it is signed.
pub struct Draft<'a> {
    pub team: &'a str,
    pub author: IdentityId,
    pub seq: u64,
    pub prev: EventId,
    pub time: String,
    pub body: &'a Body,
    pub sealing: Sealing<'a>,
    pub key_log: Option<KeyLog>,
}

impl Draft<'_> {
    pub fn sign(self, keys: &KeyGeneration) -> Result<Event> {
        ensure!(self.seq >= 1, "sequence numbers start at 1");
        ensure!(
            (self.seq == 1) == (self.prev == ZERO),
            "only the first event has no predecessor"
        );
        let (epoch, enc) = match &self.sealing {
            Sealing::Team(k) => (k.epoch, Enc::Team(k.id())),
            Sealing::Invite(s) => (0, Enc::Invite(s.id())),
            Sealing::Plain => {
                ensure!(
                    matches!(self.body, Body::KeyEpoch { .. }),
                    "only key.epoch bodies are plain"
                );
                (0, Enc::Plain)
            }
        };
        let epoch = match self.body {
            Body::KeyEpoch { epoch, .. } => *epoch,
            _ => epoch,
        };
        let mut ev = Event {
            team: self.team.to_string(),
            epoch,
            author: Author::Id(self.author),
            key_gen: keys.generation,
            seq: self.seq,
            prev: self.prev,
            time: self.time,
            enc,
            nonce: [0u8; 24],
            body: vec![],
            key_log: self.key_log,
            sig: [0u8; 64],
        };
        let plain = serde_json::to_vec(self.body)?;
        match self.sealing {
            Sealing::Team(k) => {
                let (nonce, ct) = crypto::seal(&k.key, &ev.aad(), &plain)?;
                ev.nonce = nonce;
                ev.body = ct;
            }
            Sealing::Invite(s) => {
                let (nonce, ct) = crypto::seal(&s.key(), &ev.aad(), &plain)?;
                ev.nonce = nonce;
                ev.body = ct;
            }
            Sealing::Plain => ev.body = plain,
        }
        ev.sig = keys.sign(&ev.signing_message());
        Ok(ev)
    }
}

impl Event {
    fn header_json(&self) -> Value {
        let mut v = json!({
            "v": FORMAT_VERSION, "team": self.team, "epoch": self.epoch,
            "author": self.author.to_json(), "gen": self.key_gen, "seq": self.seq,
            "prev": to_hex(&self.prev), "time": self.time, "enc": self.enc.to_json(),
            "nonce": to_b64(&self.nonce), "body": to_b64(&self.body),
        });
        if let Some(log) = &self.key_log {
            v["keylog"] = log.to_json();
        }
        v
    }

    /// The associated data that binds a body to its header.
    fn aad(&self) -> Vec<u8> {
        canonical_json(&json!({
            "v": FORMAT_VERSION, "team": self.team, "epoch": self.epoch,
            "author": self.author.to_json(), "gen": self.key_gen, "seq": self.seq,
            "prev": to_hex(&self.prev), "time": self.time, "enc": self.enc.to_json(),
        }))
    }

    fn signing_message(&self) -> Vec<u8> {
        let mut m = b"metis:team:v1:event\n".to_vec();
        m.extend_from_slice(&canonical_json(&self.header_json()));
        m
    }

    /// The exact bytes that travel and are stored.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut v = self.header_json();
        v["sig"] = Value::from(to_b64(&self.sig));
        canonical_json(&v)
    }

    pub fn id(&self) -> EventId {
        hash("event", &[&self.to_bytes()])
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let v: Value = serde_json::from_slice(bytes).context("event is not JSON")?;
        let s = |k: &str| {
            v.get(k)
                .and_then(Value::as_str)
                .ok_or_else(|| anyhow!("event has no {k}"))
        };
        let u = |k: &str| {
            v.get(k)
                .and_then(Value::as_u64)
                .ok_or_else(|| anyhow!("event has no {k}"))
        };
        let version = u("v")?;
        ensure!(
            version == FORMAT_VERSION,
            "event format v{version} isn't supported"
        );
        let nonce = from_b64(s("nonce")?)?;
        let sig = from_b64(s("sig")?)?;
        let ev = Event {
            team: s("team")?.to_string(),
            epoch: u32::try_from(u("epoch")?)?,
            author: Author::from_json(v.get("author").unwrap_or(&Value::Null))?,
            key_gen: u32::try_from(u("gen")?)?,
            seq: u("seq")?,
            prev: from_hex_n(s("prev")?)?,
            time: s("time")?.to_string(),
            enc: Enc::from_json(v.get("enc").unwrap_or(&Value::Null))?,
            nonce: nonce
                .as_slice()
                .try_into()
                .map_err(|_| anyhow!("bad nonce length"))?,
            body: from_b64(s("body")?)?,
            key_log: v.get("keylog").map(KeyLog::from_json).transpose()?,
            sig: sig
                .as_slice()
                .try_into()
                .map_err(|_| anyhow!("bad signature length"))?,
        };
        ensure!(ev.seq >= 1, "sequence numbers start at 1");
        Ok(ev)
    }

    /// Check the signature against a signing public key.
    pub fn signature_valid(&self, sign_public: &[u8; 32]) -> bool {
        verify_signature(sign_public, &self.signing_message(), &self.sig)
    }

    /// Decrypt with the given key (`None` for plain bodies). `None` when it
    /// doesn't open.
    pub fn open(&self, key: Option<&[u8; 32]>) -> Option<Body> {
        let plain = match (self.enc, key) {
            (Enc::Plain, _) => self.body.clone(),
            (_, Some(k)) => crypto::open(k, &self.nonce, &self.aad(), &self.body)?,
            (_, None) => return None,
        };
        let body: Body = serde_json::from_slice(&plain).ok()?;
        // A plain body may only be a key.epoch, whatever the header says.
        if self.enc == Enc::Plain && !matches!(body, Body::KeyEpoch { .. }) {
            return None;
        }
        Some(body)
    }
}

impl Event {
    /// An anonymous event (`docs/TEAMS.md` §4.3): no author, no signature,
    /// no chain of its own. Others accept it only once its id is anchored
    /// on-chain with a membership proof (`anchor_anon`).
    pub fn anonymous(team: &str, key: &TeamKey, time: String, body: &Body) -> Result<Event> {
        ensure!(
            !body.lead_only() && !matches!(body, Body::Identity { .. } | Body::KeyRotate { .. }),
            "that kind of update can't be anonymous"
        );
        let mut ev = Event {
            team: team.to_string(),
            epoch: key.epoch,
            author: Author::Anon,
            key_gen: 0,
            seq: 1,
            prev: ZERO,
            time,
            enc: Enc::Team(key.id()),
            nonce: [0; 24],
            body: vec![],
            key_log: None,
            sig: [0; 64],
        };
        // A random nonce makes two identical anonymous comments distinct events.
        let (nonce, ct) = crypto::seal(&key.key, &ev.aad(), &serde_json::to_vec(body)?)?;
        ev.nonce = nonce;
        ev.body = ct;
        Ok(ev)
    }
}

/// Wrap `key` for a recipient's exchange public key.
pub fn wrap_key(
    team: &str,
    key: &TeamKey,
    to: &IdentityId,
    to_gen: u32,
    exchange_public: &[u8; 32],
) -> Result<Wrap> {
    let eph = x25519_dalek::StaticSecret::from(crypto::random32()?);
    let eph_pub = x25519_dalek::PublicKey::from(&eph).to_bytes();
    let shared = eph.diffie_hellman(&x25519_dalek::PublicKey::from(*exchange_public));
    let kek = hash("wrap", &[shared.as_bytes(), &eph_pub, exchange_public]);
    let aad = wrap_aad(team, key.epoch, to);
    let (nonce, ct) = crypto::seal(&kek, &aad, &key.key)?;
    Ok(Wrap {
        to: to_hex(to),
        r#gen: to_gen,
        eph: to_hex(&eph_pub),
        nonce: to_b64(&nonce),
        ct: to_b64(&ct),
    })
}

/// Unwrap with our exchange secret of generation `wrap.gen`.
pub fn unwrap_key(
    team: &str,
    epoch: u32,
    me: &IdentityId,
    keys: &KeyGeneration,
    wrap: &Wrap,
) -> Option<TeamKey> {
    if wrap.to != to_hex(me) || wrap.r#gen != keys.generation {
        return None;
    }
    let eph_pub: [u8; 32] = from_hex_n(&wrap.eph).ok()?;
    let secret = keys.exchange_secret();
    let my_pub = x25519_dalek::PublicKey::from(&secret).to_bytes();
    let shared = secret.diffie_hellman(&x25519_dalek::PublicKey::from(eph_pub));
    let kek = hash("wrap", &[shared.as_bytes(), &eph_pub, &my_pub]);
    let nonce: [u8; 24] = from_b64(&wrap.nonce).ok()?.as_slice().try_into().ok()?;
    let key = crypto::open(
        &kek,
        &nonce,
        &wrap_aad(team, epoch, me),
        &from_b64(&wrap.ct).ok()?,
    )?;
    Some(TeamKey {
        epoch,
        key: key.as_slice().try_into().ok()?,
    })
}

fn wrap_aad(team: &str, epoch: u32, to: &IdentityId) -> Vec<u8> {
    let mut a = team.as_bytes().to_vec();
    a.extend_from_slice(&epoch.to_be_bytes());
    a.extend_from_slice(to);
    a
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::team::identity::IdentityRoot;

    fn comment(text: &str) -> Body {
        Body::Comment {
            task: "t1".into(),
            text: text.into(),
            reply_to: None,
            replaces: None,
        }
    }

    #[test]
    fn sign_round_trip_and_tamper() {
        let root = IdentityRoot::from_bytes([1; 32]);
        let keys = root.generation(0);
        let key = TeamKey::generate(0).unwrap();
        let body = comment("hello");
        let ev = Draft {
            team: "team-a",
            author: root.id(),
            seq: 1,
            prev: ZERO,
            time: "2026-11-21T10:00:00Z".into(),
            body: &body,
            sealing: Sealing::Team(&key),
            key_log: Some(root.key_log(0)),
        }
        .sign(&keys)
        .unwrap();
        let bytes = ev.to_bytes();
        let back = Event::from_bytes(&bytes).unwrap();
        assert_eq!(back, ev);
        assert_eq!(back.id(), ev.id());
        assert!(back.signature_valid(&keys.public().sign));
        assert_eq!(back.open(Some(&key.key)), Some(body));
        assert_eq!(back.open(Some(&[0; 32])), None);
        // The body is not readable on the wire.
        assert!(!String::from_utf8_lossy(&bytes).contains("hello"));

        // Changing any header field breaks the signature.
        let mut t = back.clone();
        t.seq = 2;
        assert!(!t.signature_valid(&keys.public().sign));
        let mut t = back.clone();
        t.time = "2020-01-01T00:00:00Z".into();
        assert!(!t.signature_valid(&keys.public().sign));
        // Moving the body under another header breaks decryption too.
        let other = Draft {
            team: "team-a",
            author: root.id(),
            seq: 2,
            prev: ev.id(),
            time: "x".into(),
            body: &comment("other"),
            sealing: Sealing::Team(&key),
            key_log: None,
        }
        .sign(&keys)
        .unwrap();
        let mut moved = other.clone();
        moved.body = ev.body.clone();
        moved.nonce = ev.nonce;
        assert_eq!(moved.open(Some(&key.key)), None);
    }

    #[test]
    fn plain_only_for_key_epoch() {
        let root = IdentityRoot::from_bytes([2; 32]);
        let keys = root.generation(0);
        let body = comment("x");
        let draft = Draft {
            team: "t",
            author: root.id(),
            seq: 1,
            prev: ZERO,
            time: "x".into(),
            body: &body,
            sealing: Sealing::Plain,
            key_log: None,
        };
        assert!(draft.sign(&keys).is_err());
    }

    #[test]
    fn wrap_unwrap() {
        let lead = IdentityRoot::from_bytes([3; 32]);
        let member = IdentityRoot::from_bytes([4; 32]);
        let mk = member.generation(0);
        let key = TeamKey::generate(2).unwrap();
        let w = wrap_key("team", &key, &member.id(), 0, &mk.public().exchange).unwrap();
        assert_eq!(
            unwrap_key("team", 2, &member.id(), &mk, &w),
            Some(key.clone())
        );
        // Not for someone else, another generation, team or epoch.
        assert_eq!(
            unwrap_key("team", 2, &lead.id(), &lead.generation(0), &w),
            None
        );
        assert_eq!(
            unwrap_key("team", 2, &member.id(), &member.generation(1), &w),
            None
        );
        assert_eq!(unwrap_key("other", 2, &member.id(), &mk, &w), None);
        assert_eq!(unwrap_key("team", 3, &member.id(), &mk, &w), None);
    }

    #[test]
    fn invite_sealing() {
        let root = IdentityRoot::from_bytes([5; 32]);
        let invite = InviteSecret::generate().unwrap();
        let body = Body::Identity {
            name: "Ada".into(),
            chain: None,
        };
        let ev = Draft {
            team: "t",
            author: root.id(),
            seq: 1,
            prev: ZERO,
            time: "x".into(),
            body: &body,
            sealing: Sealing::Invite(&invite),
            key_log: Some(root.key_log(0)),
        }
        .sign(&root.generation(0))
        .unwrap();
        assert_eq!(ev.enc, Enc::Invite(invite.id()));
        assert_eq!(ev.open(Some(&invite.key())), Some(body));
    }

    #[test]
    fn body_kinds_serialize_with_dotted_names() {
        let b = Body::TaskStatusChange {
            task: "t".into(),
            status: TaskStatus::InProgress,
            reason: None,
        };
        let v = serde_json::to_value(&b).unwrap();
        assert_eq!(v["kind"], "task.status");
        assert_eq!(v["status"], "in_progress");
        assert_eq!(serde_json::from_value::<Body>(v).unwrap(), b);
    }
}
