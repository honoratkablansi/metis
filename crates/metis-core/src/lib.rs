//! Metis's core: the SQLite store, Quick Add parsing, habits, imports and
//! backups, Teams, and the Midnight features (Notarize, habit seals, stakes).
//! Shared by the desktop app (GPUI, the repository root) and the Android app
//! (through `crates/metis-ffi`). Nothing here draws UI.

pub mod cli;
pub mod git_sync;
pub mod habit;
pub mod habit_cli;
pub mod habit_seal;
pub mod habit_stake;
pub mod import;
pub mod indexer;
#[cfg(feature = "native")]
pub mod native;
pub mod notarize;
#[cfg(feature = "native")]
pub mod notarize_native;
pub mod notary;
pub mod paths;
pub mod quick_parse;
pub mod secrets;
pub mod seed;
pub mod settings;
pub mod sidecar;
#[cfg(feature = "native")]
pub mod stake;
pub mod store;
mod store_edit;
pub mod style;
pub mod team;

/// The version shown in About and `metis --version` (see build.rs).
pub const VERSION: &str = env!("METIS_VERSION");
