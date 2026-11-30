//! Custody of the device's current key generation (`docs/TEAMS.md` §2.1).
//!
//! The OS keyring holds the current signing seed and chain secret, plus the
//! ones of earlier generations (to unwrap team keys that were sent to them).
//! The identity root is never stored. Like Notarize, Teams refuses to start
//! without a keyring; [`DEV_KEY_FILE_VAR`] is for development and tests.

use std::path::PathBuf;
#[cfg(test)]
use std::sync::Mutex;

use anyhow::{Context as _, Result, anyhow, bail};
use serde_json::{Value, json};

use super::crypto::{from_hex_n, to_hex};
use super::identity::KeyGeneration;

const SERVICE: &str = "dev.metis.Metis";
const ACCOUNT: &str = "team-signing-key";

/// Development and tests only: a file holding the stored keys as JSON. Must
/// not be readable by other users (Unix). Metis writes it on first use.
pub const DEV_KEY_FILE_VAR: &str = "METIS_DEV_TEAM_KEY_FILE";

/// Every key generation the device holds, oldest first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredKeys {
    pub generations: Vec<KeyGeneration>,
}

impl StoredKeys {
    pub fn current(&self) -> Option<&KeyGeneration> {
        self.generations.last()
    }

    fn to_json(&self) -> String {
        json!({"v": 1, "generations": self.generations.iter().map(|g| json!({
            "gen": g.generation, "sign": to_hex(g.signing_seed()), "chain": to_hex(g.chain_secret()),
        })).collect::<Vec<_>>()})
        .to_string()
    }

    fn from_json(text: &str) -> Result<Self> {
        let v: Value = serde_json::from_str(text).context("stored team keys are damaged")?;
        let gens = v
            .get("generations")
            .and_then(Value::as_array)
            .ok_or_else(|| anyhow!("stored team keys are damaged"))?
            .iter()
            .map(|g| {
                let s = |k: &str| {
                    g.get(k)
                        .and_then(Value::as_str)
                        .ok_or_else(|| anyhow!("missing {k}"))
                };
                Ok(KeyGeneration::from_parts(
                    g.get("gen")
                        .and_then(Value::as_u64)
                        .and_then(|n| u32::try_from(n).ok())
                        .ok_or_else(|| anyhow!("missing gen"))?,
                    from_hex_n(s("sign")?)?,
                    from_hex_n(s("chain")?)?,
                ))
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Self { generations: gens })
    }
}

/// Where the keys live. Calls block (a keyring may ask to be unlocked).
pub trait KeyStore: Send + Sync {
    fn load(&self) -> Result<Option<StoredKeys>>;
    fn save(&self, keys: &StoredKeys) -> Result<()>;
}

/// Save, then read back: a keyring that silently drops writes is caught
/// before the identity is used anywhere.
pub fn save_checked(store: &dyn KeyStore, keys: &StoredKeys) -> Result<()> {
    store.save(keys)?;
    match store.load()? {
        Some(back) if &back == keys => Ok(()),
        _ => bail!("the key store didn't keep the team keys"),
    }
}

pub fn default_store() -> Box<dyn KeyStore> {
    match std::env::var_os(DEV_KEY_FILE_VAR) {
        Some(path) => Box::new(FileKeyStore {
            path: PathBuf::from(path),
        }),
        None => Box::new(KeyringKeyStore),
    }
}

pub struct KeyringKeyStore;

impl KeyStore for KeyringKeyStore {
    fn load(&self) -> Result<Option<StoredKeys>> {
        if let Some(vault) = crate::secrets::vault() {
            return vault
                .get(ACCOUNT)?
                .map(|text| StoredKeys::from_json(&text))
                .transpose();
        }
        let entry = keyring::Entry::new(SERVICE, ACCOUNT)
            .map_err(|e| anyhow!("no OS keyring is available: {e}"))?;
        match entry.get_password() {
            Ok(text) => StoredKeys::from_json(&text).map(Some),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(anyhow!("no OS keyring is available: {e}")),
        }
    }

    fn save(&self, keys: &StoredKeys) -> Result<()> {
        if let Some(vault) = crate::secrets::vault() {
            return vault.set(ACCOUNT, &keys.to_json());
        }
        keyring::Entry::new(SERVICE, ACCOUNT)
            .and_then(|e| e.set_password(&keys.to_json()))
            .map_err(|e| anyhow!("no OS keyring is available: {e}"))
    }
}

pub struct FileKeyStore {
    pub path: PathBuf,
}

impl KeyStore for FileKeyStore {
    fn load(&self) -> Result<Option<StoredKeys>> {
        match std::fs::read_to_string(&self.path) {
            Ok(text) => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt as _;
                    let mode = std::fs::metadata(&self.path)?.permissions().mode();
                    if mode & 0o077 != 0 {
                        bail!(
                            "{} is readable by other users; chmod 600 it",
                            self.path.display()
                        );
                    }
                }
                StoredKeys::from_json(&text).map(Some)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    fn save(&self, keys: &StoredKeys) -> Result<()> {
        use std::io::Write as _;
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            opts.mode(0o600);
        }
        let mut f = opts
            .open(&self.path)
            .with_context(|| format!("writing {}", self.path.display()))?;
        f.write_all(keys.to_json().as_bytes())?;
        Ok(())
    }
}

#[cfg(test)]
#[derive(Default)]
pub struct MemoryKeyStore {
    pub keys: Mutex<Option<StoredKeys>>,
}

#[cfg(test)]
impl KeyStore for MemoryKeyStore {
    fn load(&self) -> Result<Option<StoredKeys>> {
        Ok(self.keys.lock().unwrap().clone())
    }

    fn save(&self, keys: &StoredKeys) -> Result<()> {
        *self.keys.lock().unwrap() = Some(keys.clone());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::team::identity::IdentityRoot;

    #[test]
    fn file_store_round_trip() {
        let dir = std::env::temp_dir().join(format!("metis-teamkeys-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = FileKeyStore {
            path: dir.join("keys.json"),
        };
        assert_eq!(store.load().unwrap(), None);
        let root = IdentityRoot::from_bytes([1; 32]);
        let keys = StoredKeys {
            generations: vec![root.generation(0), root.generation(1)],
        };
        save_checked(&store, &keys).unwrap();
        assert_eq!(store.load().unwrap(), Some(keys));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
