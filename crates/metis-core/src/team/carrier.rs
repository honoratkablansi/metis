//! Carriers move event bytes and encrypted blobs between team members
//! (`docs/TEAMS.md` §6). They never see plaintext: events are already
//! signed and encrypted, blobs already encrypted.
//!
//! [`FolderCarrier`] (§6.1) uses a folder the team already shares
//! (Syncthing, Nextcloud, Dropbox, a network share):
//!
//! ```text
//! <folder>/metis-team-<uuid>/
//!     <author id, first 16 hex>/<seq, 12 digits>-<event id, first 16 hex>.evt
//!     anon/<event id>.evt          anonymous posts (§4.3)
//!     blobs/<blob id>              encrypted attachments (§6.4)
//! ```
//!
//! Each person writes only their own directory, files are written to a
//! temporary name and renamed, and never modified afterwards. That is what
//! makes file-sync tools safe here, unlike sharing the SQLite database.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};

use super::crypto::to_hex;
use super::event::{Author, Event};

pub trait Carrier: Send {
    /// Publish one of our events.
    fn publish(&mut self, event: &Event) -> Result<()>;
    /// Events not returned before (raw bytes; the caller parses and checks).
    fn fetch_new(&mut self) -> Result<Vec<Vec<u8>>>;
    fn put_blob(&mut self, id: &[u8; 32], ciphertext: &[u8]) -> Result<()>;
    fn get_blob(&mut self, id: &[u8; 32]) -> Result<Option<Vec<u8>>>;
    /// Relays only: allow a member, or remove them (`member`, `removed`).
    fn set_access(&mut self, _member: &[u8; 32], _role: &str) -> Result<()> {
        Ok(())
    }
    /// Pruning (§7): remove our own events claimed before `before`
    /// (YYYY-MM-DD). Only ours: every member prunes their own.
    fn prune_before(&mut self, author: &[u8; 32], before: &str) -> Result<usize> {
        let before = before.to_string();
        self.prune_own(author, &move |ev| ev.time.as_str() >= before.as_str())
    }
    /// Remove our own event files (pruning, §7). Only our directory.
    fn prune_own(&mut self, _author: &[u8; 32], _keep: &dyn Fn(&Event) -> bool) -> Result<usize> {
        Ok(0)
    }
    /// For messages ("shared folder ~/Sync/team").
    fn describe(&self) -> String;
}

pub struct FolderCarrier {
    root: PathBuf,
    seen: HashSet<PathBuf>,
}

/// Largest event file we read (events are small; attachments are blobs).
const MAX_EVENT_BYTES: u64 = 1 << 20;

impl FolderCarrier {
    pub fn new(shared_folder: &Path, team: &str) -> Result<Self> {
        if !shared_folder.is_dir() {
            bail!(
                "the shared folder {} doesn't exist",
                shared_folder.display()
            );
        }
        // The team id becomes a directory name: keep it to a UUID's characters.
        if team.is_empty() || !team.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
            bail!("not a team id: {team:?}");
        }
        let root = shared_folder.join(format!("metis-team-{team}"));
        std::fs::create_dir_all(root.join("blobs"))?;
        Ok(Self {
            root,
            seen: HashSet::new(),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn author_dir(&self, author: Author) -> PathBuf {
        match author {
            Author::Id(id) => self.root.join(&to_hex(&id)[..16]),
            Author::Anon => self.root.join("anon"),
        }
    }

    fn event_path(&self, event: &Event) -> PathBuf {
        let id = to_hex(&event.id());
        let name = match event.author {
            Author::Id(_) => format!("{:012}-{}.evt", event.seq, &id[..16]),
            Author::Anon => format!("{id}.evt"),
        };
        self.author_dir(event.author).join(name)
    }
}

/// Write `bytes` to `path` without ever leaving a partial file there:
/// a temporary sibling, flushed, then renamed. Refuses to overwrite.
fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write as _;
    if path.exists() {
        if std::fs::read(path)? == bytes {
            return Ok(());
        }
        bail!("{} already exists with other content", path.display());
    }
    let dir = path.parent().context("no parent directory")?;
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(
        ".{}.tmp-{}",
        path.file_name().unwrap_or_default().to_string_lossy(),
        uuid::Uuid::new_v4()
    ));
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path).with_context(|| format!("writing {}", path.display()))?;
    Ok(())
}

impl Carrier for FolderCarrier {
    fn publish(&mut self, event: &Event) -> Result<()> {
        let path = self.event_path(event);
        write_new(&path, &event.to_bytes())?;
        self.seen.insert(path);
        Ok(())
    }

    fn fetch_new(&mut self) -> Result<Vec<Vec<u8>>> {
        let mut out = vec![];
        for dir in std::fs::read_dir(&self.root)? {
            let dir = dir?;
            if !dir.file_type()?.is_dir() || dir.file_name() == "blobs" {
                continue;
            }
            for file in std::fs::read_dir(dir.path())? {
                let file = file?;
                let path = file.path();
                let name = file.file_name();
                let name = name.to_string_lossy();
                // Sync tools leave temporary and conflict files around.
                if name.starts_with('.') || !name.ends_with(".evt") || self.seen.contains(&path) {
                    continue;
                }
                let meta = file.metadata()?;
                if !meta.is_file() || meta.len() > MAX_EVENT_BYTES {
                    self.seen.insert(path);
                    continue;
                }
                match std::fs::read(&path) {
                    Ok(bytes) => {
                        self.seen.insert(path);
                        out.push(bytes);
                    }
                    // Mid-sync: try again next time.
                    Err(e) => log::debug!("team folder: {}: {e}", path.display()),
                }
            }
        }
        Ok(out)
    }

    fn put_blob(&mut self, id: &[u8; 32], ciphertext: &[u8]) -> Result<()> {
        write_new(&self.root.join("blobs").join(to_hex(id)), ciphertext)
    }

    fn get_blob(&mut self, id: &[u8; 32]) -> Result<Option<Vec<u8>>> {
        match std::fs::read(self.root.join("blobs").join(to_hex(id))) {
            Ok(b) => Ok(Some(b)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    fn prune_own(&mut self, author: &[u8; 32], keep: &dyn Fn(&Event) -> bool) -> Result<usize> {
        let dir = self.author_dir(Author::Id(*author));
        let mut removed = 0;
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return Ok(0);
        };
        for file in entries {
            let path = file?.path();
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            let Ok(ev) = Event::from_bytes(&bytes) else {
                continue;
            };
            if ev.author == Author::Id(*author) && !keep(&ev) {
                std::fs::remove_file(&path)?;
                removed += 1;
            }
        }
        Ok(removed)
    }

    fn describe(&self) -> String {
        format!(
            "shared folder {}",
            self.root.parent().unwrap_or(&self.root).display()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::team::event::{Body, Sealing, TeamKey};
    use crate::team::identity::IdentityRoot;
    use crate::team::keystore::MemoryKeyStore;
    use crate::team::{Identity, LogPosition};

    const TEAM: &str = "0b5e6c1a-1111-4000-8000-000000000002";

    fn temp() -> PathBuf {
        let d = std::env::temp_dir().join(format!("metis-folder-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn two_people_exchange_events_through_a_folder() {
        let shared = temp();
        let key = TeamKey::generate(0).unwrap();
        let a = Identity::restore(
            &IdentityRoot::from_bytes([1; 32]).phrase(),
            0,
            &MemoryKeyStore::default(),
        )
        .unwrap();
        let b = Identity::restore(
            &IdentityRoot::from_bytes([2; 32]).phrase(),
            0,
            &MemoryKeyStore::default(),
        )
        .unwrap();
        let mut ca = FolderCarrier::new(&shared, TEAM).unwrap();
        let mut cb = FolderCarrier::new(&shared, TEAM).unwrap();
        let mut pa = LogPosition::default();
        let ev = pa
            .append(
                TEAM,
                &a,
                "t".into(),
                &Body::Identity {
                    name: "A".into(),
                    chain: None,
                },
                Sealing::Team(&key),
            )
            .unwrap();
        ca.publish(&ev).unwrap();
        ca.publish(&ev).unwrap(); // idempotent
        assert!(
            ca.fetch_new().unwrap().is_empty(),
            "own events aren't returned again"
        );
        let got = cb.fetch_new().unwrap();
        assert_eq!(got, vec![ev.to_bytes()]);
        assert!(cb.fetch_new().unwrap().is_empty());

        let mut pb = LogPosition::default();
        let ev2 = pb
            .append(
                TEAM,
                &b,
                "t".into(),
                &Body::Identity {
                    name: "B".into(),
                    chain: None,
                },
                Sealing::Team(&key),
            )
            .unwrap();
        cb.publish(&ev2).unwrap();
        assert_eq!(ca.fetch_new().unwrap(), vec![ev2.to_bytes()]);

        // Each author has their own directory; nothing is plaintext.
        let dirs: Vec<_> = std::fs::read_dir(ca.root())
            .unwrap()
            .map(|d| d.unwrap().file_name())
            .collect();
        assert_eq!(dirs.len(), 3, "{dirs:?}"); // two authors + blobs
        for d in std::fs::read_dir(ca.root()).unwrap() {
            let d = d.unwrap().path();
            for f in std::fs::read_dir(&d).unwrap() {
                let text = std::fs::read_to_string(f.unwrap().path()).unwrap_or_default();
                assert!(!text.contains("\"A\"") && !text.contains("\"B\""));
            }
        }

        // Temporary and conflict files from sync tools are ignored.
        std::fs::write(
            ca.root()
                .join(&crate::team::crypto::to_hex(&a.id)[..16])
                .join(".x.tmp"),
            b"junk",
        )
        .unwrap();
        std::fs::write(
            ca.root()
                .join(&crate::team::crypto::to_hex(&a.id)[..16])
                .join("conflict.txt"),
            b"junk",
        )
        .unwrap();
        assert!(cb.fetch_new().unwrap().is_empty());

        // Blobs.
        cb.put_blob(&[5; 32], b"ciphertext").unwrap();
        assert_eq!(
            ca.get_blob(&[5; 32]).unwrap().as_deref(),
            Some(&b"ciphertext"[..])
        );
        assert_eq!(ca.get_blob(&[6; 32]).unwrap(), None);
        assert!(
            cb.put_blob(&[5; 32], b"other").is_err(),
            "files are never overwritten"
        );

        // Pruning touches only our own directory.
        assert_eq!(ca.prune_own(&a.id, &|_| false).unwrap(), 1);
        let mut fresh = FolderCarrier::new(&shared, TEAM).unwrap();
        assert_eq!(fresh.fetch_new().unwrap(), vec![ev2.to_bytes()]);
        std::fs::remove_dir_all(shared).unwrap();
    }

    #[test]
    fn refuses_odd_team_ids_and_missing_folders() {
        let shared = temp();
        assert!(FolderCarrier::new(&shared, "../escape").is_err());
        assert!(FolderCarrier::new(&shared.join("missing"), TEAM).is_err());
        std::fs::remove_dir_all(shared).unwrap();
    }
}
