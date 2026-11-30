//! A platform secret store that replaces the OS keyring.
//!
//! The desktop keeps the wallet seed and the team keys in the OS keyring
//! (`keyring` crate). Android has no keyring backend: the app registers a
//! vault (backed by the Android Keystore) with [`set_vault`], and the seed
//! and team key stores use it instead of the keyring. Values are the same
//! strings the keyring would hold, under the same account names.

use std::sync::{Arc, OnceLock, RwLock};

use anyhow::Result;

pub trait PlatformVault: Send + Sync {
    fn get(&self, account: &str) -> Result<Option<String>>;
    fn set(&self, account: &str, value: &str) -> Result<()>;
}

static VAULT: OnceLock<RwLock<Option<Arc<dyn PlatformVault>>>> = OnceLock::new();

fn cell() -> &'static RwLock<Option<Arc<dyn PlatformVault>>> {
    VAULT.get_or_init(|| RwLock::new(None))
}

/// Use `vault` instead of the OS keyring from now on.
pub fn set_vault(vault: Arc<dyn PlatformVault>) {
    *cell().write().unwrap_or_else(|e| e.into_inner()) = Some(vault);
}

/// The registered vault, if the host app gave one.
pub fn vault() -> Option<Arc<dyn PlatformVault>> {
    cell().read().unwrap_or_else(|e| e.into_inner()).clone()
}
