//! The team policy (`docs/TEAMS.md` §3.1): set when the team is created,
//! changed only when every lead approves on-chain. The contract holds its
//! hash; the document itself travels encrypted to team members, who check
//! it against the chain.

use anyhow::{Result, anyhow, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::crypto::{from_hex_n, hash, to_hex};
use super::identity::IdentityId;
use crate::notary::canonical_json;

pub const MAX_LEADS: usize = 7;
pub const MIN_INACTIVE_DAYS: u32 = 30;
pub const MIN_NOTICE_DAYS: u32 = 7;
pub const MAX_BATCH_IDS: u32 = 256;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MembershipMode {
    Roster,
    Chain,
    Anonymous,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transport {
    /// `folder` or `relay`.
    pub carrier: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Anchoring {
    #[serde(rename = "task.commit")]
    pub task_commit: bool,
    #[serde(rename = "task.status")]
    pub task_status: bool,
    pub comment: bool,
    pub attachment: bool,
    pub notarized: bool,
}

impl Default for Anchoring {
    fn default() -> Self {
        Self {
            task_commit: true,
            task_status: true,
            comment: false,
            attachment: false,
            notarized: true,
        }
    }
}

impl Anchoring {
    /// Whether events of `kind` are anchored. Governance always is.
    pub fn covers(&self, kind: &str) -> bool {
        match kind {
            "policy.propose" | "policy.reject" | "member.certify" | "member.revoke"
            | "key.rotate" => true,
            "task.commit" | "task.release" => self.task_commit,
            "task.status" => self.task_status,
            "comment" => self.comment,
            "attachment" => self.attachment,
            "notarized" => self.notarized,
            _ => false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Retention {
    pub prune_allowed: bool,
    pub min_age_days: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InactiveLead {
    pub inactive_days: u32,
    pub notice_days: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeePayer {
    /// A lead's identity id (hex), or `relay`.
    pub who: String,
    /// Calls per member per day the payer accepts.
    pub fee_quota: u32,
    /// DUST (smallest units, decimal string) per month; empty = no cap.
    #[serde(default)]
    pub monthly_cap_dust: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnchorBatch {
    pub minutes: u32,
    pub max_ids: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Policy {
    pub v: u32,
    pub team: String,
    pub name: String,
    /// Lead identity ids (hex), 1 to 7.
    pub leads: Vec<String>,
    pub membership: MembershipMode,
    pub transport: Transport,
    pub anchor: Anchoring,
    pub retention: Retention,
    pub attachments_max_mb: u32,
    pub inactive_lead: InactiveLead,
    pub fee_payer: FeePayer,
    pub anchor_batch: AnchorBatch,
    /// Anonymous mode: posts per member per day.
    pub anon_daily_posts: u32,
}

impl Policy {
    /// The defaults for a new team led by `lead`.
    pub fn new(team: &str, name: &str, lead: &IdentityId, transport: Transport) -> Self {
        Self {
            v: 1,
            team: team.into(),
            name: name.into(),
            leads: vec![to_hex(lead)],
            membership: MembershipMode::Roster,
            transport,
            anchor: Anchoring::default(),
            retention: Retention {
                prune_allowed: true,
                min_age_days: 365,
            },
            attachments_max_mb: 25,
            inactive_lead: InactiveLead {
                inactive_days: 90,
                notice_days: 30,
            },
            fee_payer: FeePayer {
                who: to_hex(lead),
                fee_quota: 50,
                monthly_cap_dust: String::new(),
            },
            anchor_batch: AnchorBatch {
                minutes: 10,
                max_ids: MAX_BATCH_IDS,
            },
            anon_daily_posts: 20,
        }
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(self.v == 1, "policy version {} isn't supported", self.v);
        ensure!(!self.leads.is_empty(), "a team needs at least one lead");
        ensure!(self.leads.len() <= MAX_LEADS, "at most {MAX_LEADS} leads");
        let mut seen = std::collections::BTreeSet::new();
        for l in &self.leads {
            let id: IdentityId = from_hex_n(l).map_err(|_| anyhow!("not a lead id: {l}"))?;
            ensure!(seen.insert(id), "a lead is listed twice");
        }
        match self.transport.carrier.as_str() {
            "folder" => ensure!(
                self.transport
                    .folder
                    .as_deref()
                    .is_some_and(|f| !f.is_empty()),
                "the folder is missing"
            ),
            "relay" => ensure!(
                self.transport
                    .relay
                    .as_deref()
                    .is_some_and(|r| r.starts_with("https://")
                        || r.starts_with("http://127.0.0.1")
                        || r.starts_with("http://localhost")),
                "a relay needs an https:// address"
            ),
            other => bail!("unknown carrier {other:?}"),
        }
        ensure!(
            self.inactive_lead.inactive_days >= MIN_INACTIVE_DAYS,
            "a lead counts as inactive after at least {MIN_INACTIVE_DAYS} days"
        );
        ensure!(
            self.inactive_lead.notice_days >= MIN_NOTICE_DAYS,
            "the notice period is at least {MIN_NOTICE_DAYS} days"
        );
        ensure!(
            (1..=25).contains(&self.attachments_max_mb),
            "attachments can be 1 to 25 MB"
        );
        ensure!(
            (1..=MAX_BATCH_IDS).contains(&self.anchor_batch.max_ids),
            "a batch holds 1 to {MAX_BATCH_IDS} ids"
        );
        ensure!(
            self.anchor_batch.minutes >= 1,
            "batches go out at most every minute"
        );
        if self.fee_payer.who != "relay" {
            ensure!(
                self.leads.contains(&self.fee_payer.who),
                "the fee payer must be a lead or the relay"
            );
        } else {
            ensure!(
                self.transport.carrier == "relay",
                "the relay can pay fees only when the team uses a relay"
            );
        }
        if !self.fee_payer.monthly_cap_dust.is_empty() {
            self.fee_payer
                .monthly_cap_dust
                .parse::<u128>()
                .map_err(|_| anyhow!("the monthly cap must be a whole number"))?;
        }
        Ok(())
    }

    pub fn lead_ids(&self) -> Vec<IdentityId> {
        self.leads
            .iter()
            .filter_map(|l| from_hex_n(l).ok())
            .collect()
    }

    /// The exact bytes that are hashed and shared.
    pub fn to_bytes(&self) -> Vec<u8> {
        canonical_json(&serde_json::to_value(self).expect("a policy always serializes"))
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let p: Policy = serde_json::from_slice(bytes)?;
        ensure!(
            p.to_bytes() == bytes,
            "policy bytes aren't in canonical form"
        );
        p.validate()?;
        Ok(p)
    }

    /// What the team contract stores.
    pub fn hash(&self) -> [u8; 32] {
        hash("policy", &[&self.to_bytes()])
    }

    pub fn inactive_secs(&self) -> u64 {
        u64::from(self.inactive_lead.inactive_days) * 86_400
    }

    pub fn notice_secs(&self) -> u64 {
        u64::from(self.inactive_lead.notice_days) * 86_400
    }

    /// Human-readable differences, for the approval dialog.
    pub fn diff(&self, new: &Policy) -> Vec<String> {
        let a = serde_json::to_value(self).unwrap_or(Value::Null);
        let b = serde_json::to_value(new).unwrap_or(Value::Null);
        let mut out = vec![];
        diff_values("", &a, &b, &mut out);
        out
    }
}

fn diff_values(path: &str, a: &Value, b: &Value, out: &mut Vec<String>) {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            let keys: std::collections::BTreeSet<&String> = x.keys().chain(y.keys()).collect();
            for k in keys {
                let p = if path.is_empty() {
                    k.clone()
                } else {
                    format!("{path}.{k}")
                };
                diff_values(
                    &p,
                    x.get(k).unwrap_or(&Value::Null),
                    y.get(k).unwrap_or(&Value::Null),
                    out,
                );
            }
        }
        _ if a != b => out.push(format!("{path}: {a} → {b}")),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder() -> Transport {
        Transport {
            carrier: "folder".into(),
            folder: Some("/srv/team".into()),
            relay: None,
        }
    }

    #[test]
    fn defaults_validate_and_round_trip() {
        let p = Policy::new("team-1", "Launch", &[1; 32], folder());
        p.validate().unwrap();
        let bytes = p.to_bytes();
        assert_eq!(Policy::from_bytes(&bytes).unwrap(), p);
        assert_eq!(p.hash(), Policy::from_bytes(&bytes).unwrap().hash());
        assert_eq!(p.inactive_secs(), 90 * 86_400);
        // Pretty-printed bytes are refused: the hash must be of one form.
        let pretty = serde_json::to_vec_pretty(&p).unwrap();
        assert!(Policy::from_bytes(&pretty).is_err());
    }

    #[test]
    fn rules() {
        let base = Policy::new("t", "n", &[1; 32], folder());
        let bad = |f: &dyn Fn(&mut Policy)| {
            let mut p = base.clone();
            f(&mut p);
            p.validate().is_err()
        };
        assert!(bad(&|p| p.leads.clear()));
        assert!(bad(
            &|p| p.leads = (1..=8u8).map(|i| to_hex(&[i; 32])).collect()
        ));
        assert!(bad(&|p| p.leads.push(p.leads[0].clone())));
        assert!(bad(&|p| p.inactive_lead.inactive_days = 29));
        assert!(bad(&|p| p.inactive_lead.notice_days = 6));
        assert!(bad(&|p| p.attachments_max_mb = 26));
        assert!(bad(&|p| p.anchor_batch.max_ids = 257));
        assert!(bad(&|p| p.fee_payer.who = to_hex(&[9; 32])));
        assert!(bad(&|p| p.fee_payer.who = "relay".into()));
        assert!(bad(&|p| p.transport = Transport {
            carrier: "relay".into(),
            folder: None,
            relay: Some("http://example.org".into())
        }));
        let mut seven = base.clone();
        seven.leads = (1..=7u8).map(|i| to_hex(&[i; 32])).collect();
        seven.fee_payer.who = seven.leads[3].clone();
        seven.validate().unwrap();
    }

    #[test]
    fn diff_lists_changes() {
        let a = Policy::new("t", "n", &[1; 32], folder());
        let mut b = a.clone();
        b.retention.min_age_days = 180;
        b.anchor.comment = true;
        assert_eq!(b.diff(&b).len(), 0);
        let d = a.diff(&b);
        assert_eq!(
            d,
            vec![
                "anchor.comment: false → true".to_string(),
                "retention.min_age_days: 365 → 180".to_string()
            ]
        );
    }

    #[test]
    fn anchoring_always_covers_governance() {
        let a = Anchoring {
            task_commit: false,
            task_status: false,
            comment: false,
            attachment: false,
            notarized: false,
        };
        assert!(a.covers("member.revoke") && a.covers("key.rotate") && a.covers("policy.propose"));
        assert!(!a.covers("comment"));
    }
}
