//! Where Metis keeps its files.
//!
//! The desktop app uses the platform directories (`dirs`), overridable with
//! `METIS_DATA_DIR` / `METIS_CONFIG_DIR` / `XDG_CACHE_HOME`. Android has no
//! such directories: the app passes its private `files/` and `cache/`
//! directories once at start-up with [`set`], and they win over everything.

use std::path::PathBuf;
use std::sync::OnceLock;

/// Directories given by the host app.
#[derive(Clone, Debug)]
pub struct Paths {
    /// The database (`metis.db`) and other data.
    pub data: PathBuf,
    /// `settings.json`.
    pub config: PathBuf,
    /// Caches (ZK parameters, prover keys, temporary files).
    pub cache: PathBuf,
}

static PATHS: OnceLock<std::sync::RwLock<Option<Paths>>> = OnceLock::new();

fn cell() -> &'static std::sync::RwLock<Option<Paths>> {
    PATHS.get_or_init(|| std::sync::RwLock::new(None))
}

/// Use these directories from now on (Android; tests).
pub fn set(paths: Paths) {
    *cell().write().unwrap_or_else(|e| e.into_inner()) = Some(paths);
}

fn get() -> Option<Paths> {
    cell().read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The data directory set with [`set`], if any.
pub fn data() -> Option<PathBuf> {
    get().map(|p| p.data)
}

/// The config directory set with [`set`], if any.
pub fn config() -> Option<PathBuf> {
    get().map(|p| p.config)
}

/// The cache directory set with [`set`], if any.
pub fn cache() -> Option<PathBuf> {
    get().map(|p| p.cache)
}
