//! The wallet's chain state between runs (phase B5): the DUST state
//! (`DustLocalState`, tagged), the id of the last DUST event applied, the
//! unspent NIGHT and the last unshielded transaction id, and the DUST outputs
//! spent by transactions still in flight ("bookings"). One file per network
//! and wallet under Metis's data dir:
//! `<data dir>/midnight/<network>/native-wallet-<id>.json`, where `<id>` is
//! the start of the SHA-256 of the wallet's address.
//!
//! - No seed or secret key is in it. It does reveal which DUST outputs and
//!   NIGHT outputs belong to the wallet, their values, the wallet's address
//!   and DUST public key, and the hashes of its transactions in flight:
//!   enough to link the wallet's DUST (otherwise unlinkable to the address)
//!   to it. Mode 0600 on Unix; written to a temporary file, synced, then
//!   renamed, so a crash never leaves half a file.
//! - A next to it `.lock` file is locked (`File::lock`, an OS advisory lock)
//!   by whoever reads, changes and writes the state, and by a transaction
//!   from picking its DUST until it's handed to the node and its booking
//!   saved. Two Metis processes on the same wallet and data dir therefore
//!   never pick the same DUST output.
//! - A file of another format version, network, address or DUST key, or one
//!   that doesn't decode, is ignored (and overwritten by the next save): the
//!   wallet resyncs from the start.

use std::fs::{File, OpenOptions};
use std::io::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, anyhow};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use midnight_base_crypto::time::Timestamp;
use midnight_ledger_v9::dust::DustLocalState;
use midnight_serialize::{tagged_deserialize, tagged_serialize};
use serde::{Deserialize, Serialize};
use sha2::Digest as _;

use super::night::{NightUtxo, NightUtxos};
use super::tx::{Db, Spent};
use crate::notary::{from_hex, to_hex};

const FORMAT: &str = "metis-native-wallet";
/// Bump when the layout changes: older files are then resynced.
const VERSION: u32 = 1;

/// Which wallet a file belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    pub network_id: String,
    pub address: String,
    /// Hex of the serialized DUST public key.
    pub dust_public: String,
}

/// A transaction in flight and the DUST outputs it spends. Resolved by a
/// later sync: once the transaction is seen (a failure puts its outputs
/// back), or after its TTL without it (put back too).
#[derive(Clone, Debug)]
pub struct Booking {
    pub tx_hash: String,
    pub ttl: Timestamp,
    pub spent: Vec<Spent>,
}

/// What is kept.
#[derive(Clone)]
pub struct Saved {
    pub dust: Option<DustLocalState<Db>>,
    pub last_event: Option<u64>,
    pub events: usize,
    pub night: NightUtxos,
    pub bookings: Vec<Booking>,
}

#[derive(Serialize, Deserialize)]
struct FileBooking {
    tx_hash: String,
    ttl_secs: u64,
    /// `[nullifier, output]`, each tagged and hex.
    spent: Vec<[String; 2]>,
}

#[derive(Serialize, Deserialize)]
struct FileNight {
    last_tx: Option<u64>,
    utxos: Vec<NightUtxo>,
}

#[derive(Serialize, Deserialize)]
struct FileState {
    format: String,
    version: u32,
    network_id: String,
    address: String,
    dust_public: String,
    /// Tagged `DustLocalState`, base64.
    dust_state: Option<String>,
    last_event: Option<u64>,
    events: usize,
    night: FileNight,
    bookings: Vec<FileBooking>,
}

/// The state file of one wallet, and its lock.
#[derive(Clone, Debug)]
pub struct WalletFile {
    path: PathBuf,
    lock_path: PathBuf,
}

/// Holds the wallet's lock until dropped.
pub struct Held(#[allow(dead_code)] File);

impl WalletFile {
    /// `<dir>/native-wallet-<id>.json`; `dir` is usually
    /// `<data dir>/midnight/<network>`.
    pub fn new(dir: &Path, address: &str) -> Self {
        let id = &to_hex(&sha2::Sha256::digest(address.as_bytes()))[..16];
        Self {
            path: dir.join(format!("native-wallet-{id}.json")),
            lock_path: dir.join(format!("native-wallet-{id}.lock")),
        }
    }

    #[cfg(test)]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Wait for the wallet's lock (another Metis process may hold it while
    /// it picks DUST and submits).
    pub fn lock(&self) -> Result<Held> {
        if let Some(dir) = self.lock_path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        let file = private_options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&self.lock_path)
            .with_context(|| format!("opening {}", self.lock_path.display()))?;
        file.lock()
            .with_context(|| format!("locking {}", self.lock_path.display()))?;
        Ok(Held(file))
    }

    /// The saved state, if there is a usable one for `who`. Anything else
    /// (missing, another version or wallet, damaged) is `None`, logged.
    pub fn load(&self, who: &Identity) -> Option<Saved> {
        let text = std::fs::read_to_string(&self.path).ok()?;
        match decode(&text, who) {
            Ok(saved) => Some(saved),
            Err(e) => {
                log::warn!(
                    "ignoring the wallet state in {} ({e:#}); resyncing from the start",
                    self.path.display()
                );
                None
            }
        }
    }

    /// Write atomically, mode 0600.
    pub fn save(&self, who: &Identity, saved: &Saved) -> Result<()> {
        let text = encode(who, saved)?;
        let dir = self.path.parent().context("the state file has no folder")?;
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        let tmp = self.path.with_extension("json.tmp");
        let mut file = private_options()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp)
            .with_context(|| format!("writing {}", tmp.display()))?;
        file.write_all(text.as_bytes())
            .and_then(|_| file.sync_all())
            .with_context(|| format!("writing {}", tmp.display()))?;
        drop(file);
        std::fs::rename(&tmp, &self.path)
            .with_context(|| format!("replacing {}", self.path.display()))
    }
}

fn private_options() -> OpenOptions {
    #[allow(unused_mut)]
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    options
}

fn tagged_hex<T: midnight_serialize::Serializable + midnight_serialize::Tagged>(
    v: &T,
) -> Result<String> {
    let mut out = Vec::new();
    tagged_serialize(v, &mut out)?;
    Ok(to_hex(&out))
}

fn encode(who: &Identity, saved: &Saved) -> Result<String> {
    let dust_state = match &saved.dust {
        Some(state) => {
            let mut bytes = Vec::new();
            tagged_serialize(state, &mut bytes).context("serializing the DUST state")?;
            Some(B64.encode(bytes))
        }
        None => None,
    };
    let bookings = saved
        .bookings
        .iter()
        .map(|b| {
            Ok(FileBooking {
                tx_hash: b.tx_hash.clone(),
                ttl_secs: b.ttl.to_secs(),
                spent: b
                    .spent
                    .iter()
                    .map(|(n, u)| Ok([tagged_hex(n)?, tagged_hex(u)?]))
                    .collect::<Result<_>>()?,
            })
        })
        .collect::<Result<_>>()?;
    let file = FileState {
        format: FORMAT.into(),
        version: VERSION,
        network_id: who.network_id.clone(),
        address: who.address.clone(),
        dust_public: who.dust_public.clone(),
        dust_state,
        last_event: saved.last_event,
        events: saved.events,
        night: FileNight {
            last_tx: saved.night.last_tx,
            utxos: saved.night.utxos().cloned().collect(),
        },
        bookings,
    };
    serde_json::to_string(&file).context("encoding the wallet state")
}

fn decode(text: &str, who: &Identity) -> Result<Saved> {
    let file: FileState = serde_json::from_str(text).context("not a wallet state file")?;
    if file.format != FORMAT || file.version != VERSION {
        return Err(anyhow!(
            "format {} version {}, this Metis writes {FORMAT} version {VERSION}",
            file.format,
            file.version
        ));
    }
    if file.network_id != who.network_id
        || file.address != who.address
        || file.dust_public != who.dust_public
    {
        return Err(anyhow!("it belongs to another wallet or network"));
    }
    let dust = match file.dust_state {
        Some(b64) => {
            let bytes = B64.decode(b64).context("the DUST state is not base64")?;
            Some(
                tagged_deserialize::<DustLocalState<Db>>(&bytes[..])
                    .map_err(|e| anyhow!("the DUST state doesn't decode: {e}"))?,
            )
        }
        None => None,
    };
    let unhex = |h: &str| from_hex(h).context("not hex");
    let bookings = file
        .bookings
        .into_iter()
        .map(|b| {
            Ok(Booking {
                tx_hash: b.tx_hash,
                ttl: Timestamp::from_secs(b.ttl_secs),
                spent: b
                    .spent
                    .iter()
                    .map(|[n, u]| {
                        Ok((
                            tagged_deserialize(&unhex(n)?[..])
                                .map_err(|e| anyhow!("a booked nullifier: {e}"))?,
                            tagged_deserialize(&unhex(u)?[..])
                                .map_err(|e| anyhow!("a booked DUST output: {e}"))?,
                        ))
                    })
                    .collect::<Result<_>>()?,
            })
        })
        .collect::<Result<_>>()?;
    Ok(Saved {
        dust,
        last_event: file.last_event,
        events: file.events,
        night: NightUtxos::from_parts(file.night.utxos, file.night.last_tx),
        bookings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::keys::Keys;
    use midnight_ledger_v9::dust::INITIAL_DUST_PARAMETERS;

    fn who() -> Identity {
        Identity {
            network_id: "undeployed".into(),
            address: "mn_addr_undeployed1abc".into(),
            dust_public: "beef".into(),
        }
    }

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("metis-persist-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn saved() -> Saved {
        let mut night = NightUtxos::default();
        for m in crate::native::night::tests::fixture() {
            night.apply(&m, crate::native::night::tests::ADDR).unwrap();
        }
        Saved {
            dust: Some(DustLocalState::new(INITIAL_DUST_PARAMETERS)),
            last_event: Some(131),
            events: 120,
            night,
            bookings: vec![],
        }
    }

    #[test]
    fn round_trip_and_mode() {
        let d = dir("rt");
        let f = WalletFile::new(&d, &who().address);
        assert!(f.load(&who()).is_none());
        let s = saved();
        f.save(&who(), &s).unwrap();
        let back = f.load(&who()).unwrap();
        assert_eq!(back.last_event, Some(131));
        assert_eq!(back.events, 120);
        assert_eq!(back.night, s.night);
        let (mut a, mut b) = (Vec::new(), Vec::new());
        tagged_serialize(s.dust.as_ref().unwrap(), &mut a).unwrap();
        tagged_serialize(back.dust.as_ref().unwrap(), &mut b).unwrap();
        assert_eq!(a, b);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(f.path()).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        // No temporary file left behind.
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 1);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn other_wallets_versions_and_damage_are_ignored() {
        let d = dir("ign");
        let f = WalletFile::new(&d, &who().address);
        f.save(&who(), &saved()).unwrap();
        let mut other = who();
        other.dust_public = "cafe".into();
        assert!(f.load(&other).is_none());
        let mut other = who();
        other.network_id = "preview".into();
        assert!(f.load(&other).is_none());
        let text = std::fs::read_to_string(f.path()).unwrap();
        std::fs::write(f.path(), text.replace("\"version\":1", "\"version\":0")).unwrap();
        assert!(f.load(&who()).is_none());
        std::fs::write(f.path(), &text[..text.len() / 2]).unwrap();
        assert!(f.load(&who()).is_none());
        std::fs::write(
            f.path(),
            text.replace("\"dust_state\":\"", "\"dust_state\":\"AAAA"),
        )
        .unwrap();
        assert!(f.load(&who()).is_none());
        std::fs::write(f.path(), &text).unwrap();
        assert!(f.load(&who()).is_some());
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// Bookings keep their outputs exactly (made-up values: a real DUST
    /// output needs a chain).
    #[test]
    fn bookings_round_trip() {
        use midnight_base_crypto::hash::HashOutput;
        use midnight_ledger_v9::dust::{DustNullifier, InitialNonce, QualifiedDustOutput};
        use midnight_transient_crypto::curve::Fr;
        let d = dir("book");
        let f = WalletFile::new(&d, &who().address);
        let mut s = saved();
        let owner = Keys::derive(&[2; 32]).unwrap().dust_public();
        let spent: Spent = (
            DustNullifier(Fr::from(77u64)),
            QualifiedDustOutput {
                initial_value: 123_456_789,
                owner,
                nonce: Fr::from(9u64),
                seq: 3,
                ctime: Timestamp::from_secs(1_795_106_400),
                backing_night: InitialNonce(HashOutput([4; 32])),
                mt_index: 17,
            },
        );
        s.bookings = vec![Booking {
            tx_hash: "ab".repeat(32),
            ttl: Timestamp::from_secs(42),
            spent: vec![spent],
        }];
        f.save(&who(), &s).unwrap();
        let back = f.load(&who()).unwrap();
        assert_eq!(back.bookings.len(), 1);
        assert_eq!(back.bookings[0].tx_hash, "ab".repeat(32));
        assert_eq!(back.bookings[0].ttl, Timestamp::from_secs(42));
        assert_eq!(back.bookings[0].spent, vec![spent]);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// The lock is exclusive across open files (as across processes).
    #[test]
    fn lock_is_exclusive() {
        let d = dir("lock");
        let f = WalletFile::new(&d, &who().address);
        let held = f.lock().unwrap();
        let other = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&f.lock_path)
            .unwrap();
        assert!(other.try_lock().is_err());
        drop(held);
        assert!(other.try_lock().is_ok());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn file_names_depend_on_the_address_only() {
        let k = Keys::derive(&[1; 32]).unwrap();
        let a = k.night_address("undeployed").unwrap();
        let f = WalletFile::new(Path::new("/x"), &a);
        let name = f.path().file_name().unwrap().to_string_lossy().to_string();
        assert!(name.starts_with("native-wallet-") && name.ends_with(".json"));
        assert!(!name.contains(&a));
        assert_eq!(WalletFile::new(Path::new("/x"), &a).path(), f.path());
    }
}
