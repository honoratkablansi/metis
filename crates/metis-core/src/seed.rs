//! Custody of the Notarize wallet seed (`docs/NOTARIZE.md` §4).
//!
//! The seed is 32 random bytes, made on first enable and kept in the OS
//! keyring (Secret Service on Linux, Keychain on macOS, Credential Manager on
//! Windows). The native backend derives the wallet keys from it in-process;
//! the sidecar gets it over its stdin only. It never goes to disk in plain
//! text, an environment variable, argv or a log line.
//!
//! When no keyring is available (a headless session without a Secret Service)
//! Notarize refuses to start, with a message saying so. The only fallback is
//! [`DEV_SEED_FILE_VAR`]: a file holding the seed, honoured on the local
//! devnet (`undeployed`) only, for development and tests.

use std::fmt;
use std::path::{Path, PathBuf};
#[cfg(test)]
use std::sync::Mutex;

use crate::notary::{from_hex32, to_hex};

/// Keyring service name (the app id).
const SERVICE: &str = "dev.metis.Metis";
/// Keyring account name of the wallet seed.
const ACCOUNT: &str = "midnight-wallet-seed";

/// Development and tests only: the path of a file holding the wallet seed as
/// 64 hex digits. Used instead of the keyring, and only on the `undeployed`
/// network (a local devnet). On Unix the file must not be readable by others.
pub const DEV_SEED_FILE_VAR: &str = "METIS_DEV_SEED_FILE";
/// Test-only: names one public network (`preview` or `preprod`) on which
/// [`DEV_SEED_FILE_VAR`] is honoured too, for end-to-end tests with a test
/// wallet. Unset (the default), the seed file stays refused off the devnet.
pub const DEV_SEED_PUBLIC_VAR: &str = "METIS_DEV_SEED_FILE_ON_PUBLIC_NETWORK";

/// The wallet's master seed. `Debug` doesn't show it; the bytes are wiped
/// (best effort) when it's dropped.
#[derive(Clone, PartialEq, Eq)]
pub struct Seed([u8; 32]);

impl Seed {
    pub fn generate() -> Result<Self, SeedError> {
        let mut bytes = [0u8; 32];
        getrandom::fill(&mut bytes)
            .map_err(|e| SeedError::Other(format!("the OS random generator failed: {e}")))?;
        Ok(Self(bytes))
    }

    #[cfg(test)]
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// 64 hex digits (an optional `0x` prefix and surrounding space allowed).
    pub fn from_hex(hex: &str) -> Result<Self, SeedError> {
        let hex = hex.trim();
        let hex = hex.strip_prefix("0x").unwrap_or(hex);
        // The error names the problem, never the value.
        from_hex32(hex)
            .map(Self)
            .map_err(|_| SeedError::Malformed("not 32 bytes of hex".into()))
    }

    /// For the sidecar's `init` only.
    pub fn to_hex(&self) -> String {
        to_hex(&self.0)
    }

    /// The bytes, to derive the wallet keys in-process (native backend).
    /// Don't copy, store or show them.
    #[cfg_attr(not(feature = "native"), allow(dead_code))]
    pub fn expose_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// The 24-word BIP-39 (English) encoding of the seed bytes. It restores
    /// this wallet in Metis. It is *not* a Lace recovery phrase: wallets that
    /// derive their seed from words with BIP-39's PBKDF2 step get another one.
    pub fn phrase(&self) -> String {
        match bip39::Mnemonic::from_entropy(&self.0) {
            Ok(m) => m.to_string(),
            // 32 bytes is a valid BIP-39 entropy length.
            Err(_) => unreachable!("32 bytes always encode as 24 words"),
        }
    }

    /// The seed back from its 24 words (see [`Seed::phrase`]).
    pub fn from_phrase(phrase: &str) -> Result<Self, SeedError> {
        let words = phrase.split_whitespace().collect::<Vec<_>>().join(" ");
        let m = bip39::Mnemonic::parse_normalized(&words.to_lowercase())
            .map_err(|e| SeedError::Malformed(format!("not a valid recovery phrase: {e}")))?;
        let bytes: [u8; 32] = m
            .to_entropy()
            .try_into()
            .map_err(|_| SeedError::Malformed("a recovery phrase has 24 words".into()))?;
        Ok(Self(bytes))
    }
}

impl fmt::Debug for Seed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Seed(…)")
    }
}

impl Drop for Seed {
    fn drop(&mut self) {
        // Best effort: copies may exist elsewhere (strings sent to the sidecar).
        self.0.fill(0);
        std::hint::black_box(&self.0);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SeedError {
    /// No usable keyring (no Secret Service in a headless session, a locked
    /// or refused keyring…).
    Unavailable(String),
    /// What's stored isn't a seed.
    Malformed(String),
    Other(String),
}

impl fmt::Display for SeedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SeedError::Unavailable(why) => write!(
                f,
                "no OS keyring is available to keep the wallet seed ({why}). Notarize needs one: \
                 on Linux, a Secret Service such as GNOME Keyring or KWallet, unlocked"
            ),
            SeedError::Malformed(why) => write!(f, "the stored wallet seed is damaged: {why}"),
            SeedError::Other(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for SeedError {}

/// Where the seed lives. Implementations block (a keyring may ask the user
/// to unlock it), so call them off the UI thread.
pub trait SeedStore: Send + Sync {
    fn load(&self) -> Result<Option<Seed>, SeedError>;
    fn save(&self, seed: &Seed) -> Result<(), SeedError>;
    /// A short name for messages ("OS keyring", "development seed file").
    fn describe(&self) -> &'static str;
}

/// The seed, made and saved first if there is none yet. Read back after
/// saving, so a keyring that silently drops writes is caught now rather
/// than after funds were sent to the address.
pub fn load_or_create(store: &dyn SeedStore) -> Result<Seed, SeedError> {
    if let Some(seed) = store.load()? {
        return Ok(seed);
    }
    let seed = Seed::generate()?;
    store.save(&seed)?;
    match store.load()? {
        Some(back) if back == seed => Ok(seed),
        _ => Err(SeedError::Unavailable(format!(
            "the {} didn't keep the new seed",
            store.describe()
        ))),
    }
}

/// The seed store for a network: the OS keyring, or the development seed
/// file when [`DEV_SEED_FILE_VAR`] is set and the network is `undeployed`.
/// The variable is refused on any other network.
pub fn store_for(network: &str) -> Result<Box<dyn SeedStore>, SeedError> {
    store_for_with(
        network,
        std::env::var_os(DEV_SEED_FILE_VAR),
        std::env::var(DEV_SEED_PUBLIC_VAR).ok(),
    )
}

fn store_for_with(
    network: &str,
    dev_seed_file: Option<std::ffi::OsString>,
    public_test_network: Option<String>,
) -> Result<Box<dyn SeedStore>, SeedError> {
    let allowed = network == "undeployed"
        || (public_test_network.as_deref() == Some(network)
            && matches!(network, "preview" | "preprod"));
    match dev_seed_file {
        Some(path) if allowed => Ok(Box::new(FileSeedStore {
            path: PathBuf::from(path),
        })),
        Some(_) => Err(SeedError::Other(format!(
            "{DEV_SEED_FILE_VAR} is set, but it's only honoured on the local devnet (undeployed), not {network}: \
             unset it to use the OS keyring"
        ))),
        None => Ok(Box::new(KeyringSeedStore)),
    }
}

/// The OS keyring (`keyring` crate).
pub struct KeyringSeedStore;

impl KeyringSeedStore {
    fn entry() -> Result<keyring::Entry, SeedError> {
        keyring::Entry::new(SERVICE, ACCOUNT).map_err(keyring_error)
    }
}

/// Keyring errors as ours. Only `Display` is used: some variants carry the
/// stored bytes in their `Debug` form.
fn keyring_error(e: keyring::Error) -> SeedError {
    match e {
        keyring::Error::NoStorageAccess(_)
        | keyring::Error::NoDefaultStore
        | keyring::Error::PlatformFailure(_) => SeedError::Unavailable(e.to_string()),
        keyring::Error::BadEncoding(_) | keyring::Error::BadDataFormat(..) => {
            SeedError::Malformed("not readable".into())
        }
        other => SeedError::Other(format!("keyring: {other}")),
    }
}

impl SeedStore for KeyringSeedStore {
    fn load(&self) -> Result<Option<Seed>, SeedError> {
        if let Some(vault) = crate::secrets::vault() {
            return match vault.get(ACCOUNT) {
                Ok(Some(hex)) => Seed::from_hex(&hex).map(Some),
                Ok(None) => Ok(None),
                Err(e) => Err(SeedError::Unavailable(format!("{e:#}"))),
            };
        }
        match Self::entry()?.get_password() {
            Ok(hex) => Seed::from_hex(&hex).map(Some),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(keyring_error(e)),
        }
    }

    fn save(&self, seed: &Seed) -> Result<(), SeedError> {
        if let Some(vault) = crate::secrets::vault() {
            return vault
                .set(ACCOUNT, &seed.to_hex())
                .map_err(|e| SeedError::Unavailable(format!("{e:#}")));
        }
        Self::entry()?
            .set_password(&seed.to_hex())
            .map_err(keyring_error)
    }

    fn describe(&self) -> &'static str {
        if crate::secrets::vault().is_some() {
            "Android Keystore"
        } else {
            "OS keyring"
        }
    }
}

/// Development only: a file with the seed's hex ([`DEV_SEED_FILE_VAR`]).
/// It is never created: the developer provides it (e.g. from a funded
/// devnet wallet).
pub struct FileSeedStore {
    path: PathBuf,
}

impl FileSeedStore {
    fn check_permissions(path: &Path) -> Result<(), SeedError> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(path)
                .map_err(|e| SeedError::Other(format!("{}: {e}", path.display())))?
                .permissions()
                .mode();
            if mode & 0o077 != 0 {
                return Err(SeedError::Other(format!(
                    "{} is readable by other users (mode {:o}); chmod 600 it",
                    path.display(),
                    mode & 0o777
                )));
            }
        }
        #[cfg(not(unix))]
        let _ = path;
        Ok(())
    }
}

impl SeedStore for FileSeedStore {
    fn load(&self) -> Result<Option<Seed>, SeedError> {
        Self::check_permissions(&self.path)?;
        let text = std::fs::read_to_string(&self.path)
            .map_err(|e| SeedError::Other(format!("{}: {e}", self.path.display())))?;
        Seed::from_hex(&text).map(Some)
    }

    fn save(&self, _seed: &Seed) -> Result<(), SeedError> {
        Err(SeedError::Other(format!(
            "{DEV_SEED_FILE_VAR} points at a file Metis doesn't write; put a seed in it"
        )))
    }

    fn describe(&self) -> &'static str {
        "development seed file"
    }
}

/// In memory, for tests.
#[cfg(test)]
#[derive(Default)]
pub struct MemorySeedStore {
    seed: Mutex<Option<Seed>>,
    /// Simulates a missing keyring.
    pub unavailable: bool,
    /// Simulates a keyring that accepts writes but keeps nothing.
    pub forgetful: bool,
}

#[cfg(test)]
impl MemorySeedStore {
    /// A store whose keyring is missing.
    pub fn missing() -> Self {
        Self {
            unavailable: true,
            ..Default::default()
        }
    }
}

#[cfg(test)]
impl SeedStore for MemorySeedStore {
    fn load(&self) -> Result<Option<Seed>, SeedError> {
        if self.unavailable {
            return Err(SeedError::Unavailable(
                "no Secret Service on the bus".into(),
            ));
        }
        Ok(self.seed.lock().map_err(|_| poisoned())?.clone())
    }

    fn save(&self, seed: &Seed) -> Result<(), SeedError> {
        if self.unavailable {
            return Err(SeedError::Unavailable(
                "no Secret Service on the bus".into(),
            ));
        }
        if !self.forgetful {
            *self.seed.lock().map_err(|_| poisoned())? = Some(seed.clone());
        }
        Ok(())
    }

    fn describe(&self) -> &'static str {
        "test store"
    }
}

#[cfg(test)]
fn poisoned() -> SeedError {
    SeedError::Other("seed store lock poisoned".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_use_creates_and_keeps_the_seed() {
        let store = MemorySeedStore::default();
        let a = load_or_create(&store).unwrap();
        let b = load_or_create(&store).unwrap();
        assert_eq!(a, b, "the second call reads the stored seed");
        assert_ne!(a.to_hex(), "00".repeat(32));
    }

    #[test]
    fn no_keyring_is_a_clear_error() {
        let store = MemorySeedStore {
            unavailable: true,
            ..Default::default()
        };
        let err = load_or_create(&store).unwrap_err();
        assert!(matches!(err, SeedError::Unavailable(_)));
        assert!(err.to_string().contains("no OS keyring"), "{err}");
        let forgetful = MemorySeedStore {
            forgetful: true,
            ..Default::default()
        };
        assert!(matches!(
            load_or_create(&forgetful),
            Err(SeedError::Unavailable(_))
        ));
    }

    #[test]
    fn debug_hides_the_seed() {
        let seed = Seed::from_bytes([0xab; 32]);
        assert_eq!(format!("{seed:?}"), "Seed(…)");
        assert!(!format!("{:?}", Some(seed)).contains("ab"));
    }

    #[test]
    fn phrase_round_trips_and_matches_bip39() {
        // BIP-39 English test vector: entropy 0x00…00 (32 bytes).
        let zero = Seed::from_bytes([0; 32]);
        assert_eq!(
            zero.phrase(),
            "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon \
             abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon \
             abandon art"
        );
        let seed = Seed::generate().unwrap();
        let phrase = seed.phrase();
        assert_eq!(phrase.split(' ').count(), 24);
        assert_eq!(Seed::from_phrase(&phrase).unwrap(), seed);
        // Extra spaces, line breaks and capitals are fine.
        let messy = phrase.to_uppercase().replace(' ', "  \n");
        assert_eq!(Seed::from_phrase(&messy).unwrap(), seed);
    }

    #[test]
    fn bad_phrases_and_hex_are_rejected_without_echo() {
        let err = Seed::from_phrase("abandon abandon").unwrap_err();
        assert!(matches!(err, SeedError::Malformed(_)));
        // 12 valid words are a valid mnemonic but not a 32-byte seed.
        let twelve = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
        assert!(Seed::from_phrase(twelve).is_err());
        let err = Seed::from_hex("zz-secret-zz").unwrap_err();
        assert!(!err.to_string().contains("secret"), "{err}");
        assert_eq!(
            Seed::from_hex(&format!(" 0x{} \n", "0f".repeat(32))).unwrap(),
            Seed::from_bytes([0x0f; 32])
        );
    }

    #[test]
    fn the_dev_seed_file_is_for_the_devnet_only() {
        let dir = std::env::temp_dir().join(format!("metis-seed-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("seed");
        std::fs::write(&path, "11".repeat(32)).unwrap();
        let store = FileSeedStore { path: path.clone() };
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
            assert!(store.load().unwrap_err().to_string().contains("chmod 600"));
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        assert_eq!(store.load().unwrap(), Some(Seed::from_bytes([0x11; 32])));
        assert!(store.save(&Seed::from_bytes([0; 32])).is_err());

        let file = Some(path.clone().into_os_string());
        let dev = store_for_with("undeployed", file.clone(), None).unwrap();
        assert_eq!(dev.describe(), "development seed file");
        let refused = store_for_with("preview", file.clone(), None).err().unwrap();
        assert!(
            refused
                .to_string()
                .contains("only honoured on the local devnet")
        );
        assert_eq!(
            store_for_with("preview", None, None)
                .ok()
                .unwrap()
                .describe(),
            "OS keyring"
        );
        // The test-only override names the one public network allowed.
        let preview = store_for_with("preview", file.clone(), Some("preview".into()));
        assert_eq!(preview.ok().unwrap().describe(), "development seed file");
        assert!(store_for_with("preprod", file.clone(), Some("preview".into())).is_err());
        assert!(store_for_with("mainnet", file.clone(), Some("mainnet".into())).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
