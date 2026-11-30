//! Teams (`docs/TEAMS.md`): shared projects with co-leads, signed and
//! encrypted events, pre-rotated identity keys, and on-chain governance.
//!
//! - [`identity`]: identity root, key generations, key logs (§2).
//! - [`event`]: the signed, encrypted event format (§5).
//! - [`verify`]: which events to believe (§2.2, §4, §5).
//! - [`keystore`]: keyring custody of the device's keys (§2.1).
//! - [`contract`]: the team contract's hashes, proposals and ledger (§3.3).
//! - [`program`]: building its calls and deploy (`native` feature).

#![allow(dead_code)] // The UI and sync engine that use all of this come in T2.

pub mod anchor;
pub mod blob;
pub mod carrier;
pub mod chain;
pub mod cli;
pub mod contract;
pub mod crypto;
pub mod db;
pub mod event;
pub mod governance;
pub mod identity;
pub mod keystore;
pub mod policy;
#[cfg(feature = "native")]
pub mod program;
/// Without the native engine there are no contract calls; the action type
/// still exists so the app compiles.
#[cfg(not(feature = "native"))]
pub mod program {
    pub use super::contract::Action;
}
pub mod relay;
pub mod session;
pub mod verify;
pub mod view;

#[cfg(all(test, feature = "native"))]
mod devnet_tests;
#[cfg(test)]
mod tests;

use anyhow::{Result, bail, ensure};

use event::{Body, Draft, Event, EventId, Sealing, ZERO};
use identity::{IdentityId, IdentityRoot, KeyGeneration, KeyLog};
use keystore::{KeyStore, StoredKeys, save_checked};

/// This device's identity: its public key log and the key generations it
/// holds. The root isn't here; it's only in the person's recovery phrase.
#[derive(Clone, Debug)]
pub struct Identity {
    pub id: IdentityId,
    pub key_log: KeyLog,
    pub keys: StoredKeys,
}

impl Identity {
    /// Make a new identity and save its keys. Returns the root so the caller
    /// can show the recovery phrase once; drop it afterwards.
    pub fn create(store: &dyn KeyStore) -> Result<(Self, IdentityRoot)> {
        if store.load()?.is_some() {
            bail!("this device already has a team identity");
        }
        let root = IdentityRoot::generate()?;
        let keys = StoredKeys {
            generations: vec![root.generation(0)],
        };
        save_checked(store, &keys)?;
        Ok((
            Self {
                id: root.id(),
                key_log: root.key_log(0),
                keys,
            },
            root,
        ))
    }

    /// Replace the current key with the next one (§2.2). Needs the recovery
    /// phrase: only the root can make the next generation.
    pub fn rotate(&mut self, phrase: &str, store: &dyn KeyStore) -> Result<()> {
        let root = IdentityRoot::from_phrase(phrase)?;
        ensure!(
            root.id() == self.id,
            "that recovery phrase belongs to another identity"
        );
        let next = self.key_log.current_generation() + 1;
        let mut keys = self.keys.clone();
        keys.generations.push(root.generation(next));
        save_checked(store, &keys)?;
        self.keys = keys;
        self.key_log = root.key_log(next);
        Ok(())
    }

    /// Rebuild a device's identity from the recovery phrase alone (new
    /// computer): every generation up to `generation` is derived again.
    pub fn restore(phrase: &str, generation: u32, store: &dyn KeyStore) -> Result<Self> {
        let root = IdentityRoot::from_phrase(phrase)?;
        let keys = StoredKeys {
            generations: (0..=generation).map(|g| root.generation(g)).collect(),
        };
        save_checked(store, &keys)?;
        Ok(Self {
            id: root.id(),
            key_log: root.key_log(generation),
            keys,
        })
    }

    pub fn current(&self) -> &KeyGeneration {
        self.keys.current().expect("an identity always holds a key")
    }
}

/// Where an author is in their own log for one team.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LogPosition {
    pub seq: u64,
    pub tip: Option<EventId>,
}

impl LogPosition {
    /// Sign the next event in this team and advance.
    pub fn append(
        &mut self,
        team: &str,
        me: &Identity,
        time: String,
        body: &Body,
        sealing: Sealing<'_>,
    ) -> Result<Event> {
        let with_log = matches!(body, Body::Identity { .. } | Body::KeyRotate { .. });
        let ev = Draft {
            team,
            author: me.id,
            seq: self.seq + 1,
            prev: self.tip.unwrap_or(ZERO),
            time,
            body,
            sealing,
            key_log: with_log.then(|| me.key_log.clone()),
        }
        .sign(me.current())?;
        self.seq = ev.seq;
        self.tip = Some(ev.id());
        Ok(ev)
    }

    /// The `key.rotate` body for this team after a rotation: vouches for
    /// everything up to our last event here.
    pub fn rotation_body(&self) -> Body {
        Body::KeyRotate {
            last_good_seq: self.seq,
            last_good_id: self.tip.map(|t| crypto::to_hex(&t)),
        }
    }
}
