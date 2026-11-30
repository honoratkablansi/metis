//! The team contract's prover keys (`docs/TEAMS.md` §3.3). Unlike the
//! notary's, they are not built into Metis (151 MB for the 11 circuits):
//! each is fetched the first time it's needed and kept in a cache, and is
//! only ever used if its SHA-256 is the one pinned at compile time
//! (`midnight/team/managed/team/keys/provers.sha256`, written by
//! `midnight/team/build.sh`). Verifier keys and circuits are built in
//! (`crate::team::program::Circuit`).
//!
//! Where a key `<circuit>.prover` is looked for, in order:
//! 1. `$METIS_TEAM_KEYS_DIR` (development and tests), if set: only there;
//! 2. the cache, `$XDG_CACHE_HOME/metis/team-keys`, else
//!    `~/.cache/metis/team-keys`;
//! 3. downloaded from [`DEFAULT_URL`] (or `$METIS_TEAM_KEYS_URL`) into the
//!    cache.

use std::fs;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail, ensure};
use sha2::{Digest as _, Sha256};

use super::Failure;

/// Set to a directory holding the `.prover` files to use them from there.
pub const KEYS_DIR_VAR: &str = "METIS_TEAM_KEYS_DIR";
/// Set to override [`DEFAULT_URL`].
pub const KEYS_URL_VAR: &str = "METIS_TEAM_KEYS_URL";
/// Where the keys are published; `{circuit}` is replaced by the circuit's
/// name. A URL without `{circuit}` is a base: `/<circuit>.prover` is added.
pub const DEFAULT_URL: &str =
    "https://github.com/honoratkablansi/metis/releases/download/team-keys-v1/{circuit}.prover";

/// `sha256sum` output for the compiled prover keys.
const PINNED: &str = include_str!("../../../../midnight/team/managed/team/keys/provers.sha256");

/// No prover key is larger than this (the largest is about 23 MB).
const MAX_KEY_BYTES: u64 = 64 * 1024 * 1024;

/// The pinned SHA-256 of `<circuit>.prover`.
pub fn pinned_hash(circuit: &str) -> Result<[u8; 32]> {
    let file = format!("{circuit}.prover");
    let line = PINNED
        .lines()
        .find(|l| l.split_whitespace().nth(1) == Some(file.as_str()))
        .ok_or_else(|| anyhow!("no pinned hash for the team circuit '{circuit}'"))?;
    let hex = line.split_whitespace().next().unwrap_or_default();
    crate::team::crypto::from_hex_n(hex)
}

/// Where to look for keys, and where to fetch them from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    /// Use only this directory (`$METIS_TEAM_KEYS_DIR`).
    pub dir: Option<PathBuf>,
    /// The cache directory, if there is a home to put it in.
    pub cache: Option<PathBuf>,
    /// The download URL template.
    pub url: String,
}

impl Source {
    pub fn from_env() -> Self {
        let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
        Self {
            dir: var(KEYS_DIR_VAR).map(PathBuf::from),
            cache: crate::paths::cache()
                .or_else(|| var("XDG_CACHE_HOME").map(PathBuf::from))
                .or_else(|| var("HOME").map(|h| PathBuf::from(h).join(".cache")))
                .map(|c| c.join("metis").join("team-keys")),
            url: var(KEYS_URL_VAR)
                .and_then(|u| u.into_string().ok())
                .unwrap_or_else(|| DEFAULT_URL.to_owned()),
        }
    }

    fn url_for(&self, circuit: &str) -> String {
        if self.url.contains("{circuit}") {
            self.url.replace("{circuit}", circuit)
        } else {
            format!("{}/{circuit}.prover", self.url.trim_end_matches('/'))
        }
    }
}

/// `bytes` must be the compiled `<circuit>.prover`.
pub fn check(circuit: &str, bytes: &[u8], from: &str) -> Result<()> {
    let want = pinned_hash(circuit)?;
    let got: [u8; 32] = Sha256::digest(bytes).into();
    if got != want {
        bail!(Failure::Params(format!(
            "the {circuit} prover key from {from} is not the one this Metis was built with \
             (SHA-256 {}, expected {}); refusing to use it",
            crate::team::crypto::to_hex(&got),
            crate::team::crypto::to_hex(&want),
        )));
    }
    Ok(())
}

fn read_checked(circuit: &str, path: &Path) -> Result<Vec<u8>> {
    let bytes = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    check(circuit, &bytes, &path.display().to_string())?;
    Ok(bytes)
}

/// The prover key of `circuit`, checked: from the keys directory, the cache,
/// or downloaded into the cache. The prover calls it; calling it before
/// proving shows a download problem as such.
pub fn load(circuit: &str) -> Result<Vec<u8>> {
    load_from(&Source::from_env(), circuit)
}

pub fn load_from(source: &Source, circuit: &str) -> Result<Vec<u8>> {
    let file = format!("{circuit}.prover");
    // Fails early for a name that isn't a team circuit.
    pinned_hash(circuit)?;
    if let Some(dir) = &source.dir {
        return read_checked(circuit, &dir.join(&file));
    }
    let cache = source.cache.as_ref().ok_or_else(|| {
        anyhow!(Failure::Params(format!(
            "no cache directory for the team prover keys (set {KEYS_DIR_VAR} or HOME)"
        )))
    })?;
    let cached = cache.join(&file);
    if cached.is_file() {
        match read_checked(circuit, &cached) {
            Ok(bytes) => return Ok(bytes),
            // A damaged or stale cached key: fetch it again.
            Err(e) => {
                log::warn!("{e:#}; downloading it again");
                fs::remove_file(&cached)
                    .with_context(|| format!("removing {}", cached.display()))?;
            }
        }
    }
    download(circuit, &source.url_for(circuit), &cached)
}

fn download(circuit: &str, url: &str, to: &Path) -> Result<Vec<u8>> {
    let dir = to.parent().context("the cache path has no directory")?;
    fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_global(Some(Duration::from_secs(15 * 60)))
        .http_status_as_error(false)
        .build()
        .into();
    log::info!("downloading the {circuit} prover key from {url}");
    let net = |e: &dyn std::fmt::Display| {
        anyhow!(Failure::Params(format!(
            "can't download the {circuit} prover key from {url}: {e}"
        )))
    };
    let response = agent.get(url).call().map_err(|e| net(&e))?;
    let status = response.status();
    ensure!(status.is_success(), net(&format!("HTTP {status}")));
    let mut bytes = Vec::new();
    response
        .into_body()
        .into_with_config()
        .limit(MAX_KEY_BYTES)
        .reader()
        .read_to_end(&mut bytes)
        .map_err(|e| net(&e))?;
    check(circuit, &bytes, url)?;
    // Write to a temporary name, then rename: never a partial file in the
    // cache under the real name.
    let tmp = dir.join(format!(".{circuit}.prover.{}.tmp", std::process::id()));
    let mut f = fs::File::create(&tmp).with_context(|| format!("creating {}", tmp.display()))?;
    f.write_all(&bytes)
        .and_then(|()| f.sync_all())
        .with_context(|| format!("writing {}", tmp.display()))?;
    fs::rename(&tmp, to).with_context(|| format!("moving the key to {}", to.display()))?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::team::program::Circuit;

    fn temp(name: &str) -> PathBuf {
        let d =
            std::env::temp_dir().join(format!("metis-team-keys-{name}-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    /// A URL nothing listens on (the discard port on localhost): any attempt
    /// to download fails at once, without the network.
    const NOWHERE: &str = "http://127.0.0.1:9/{circuit}.prover";

    #[test]
    fn every_circuit_has_a_pinned_hash() {
        for c in Circuit::ALL {
            assert!(pinned_hash(c.name()).is_ok(), "{}", c.name());
        }
        assert_eq!(
            crate::team::crypto::to_hex(&pinned_hash("adopt").unwrap()),
            "bdac6361e7b1d6478fa05b65c57755107583098501404b64416afc2b7790c77c"
        );
        assert!(pinned_hash("notarize").is_err());
        assert!(pinned_hash("adopt.prover").is_err());
    }

    #[test]
    fn urls() {
        let mut s = Source {
            dir: None,
            cache: None,
            url: DEFAULT_URL.into(),
        };
        assert_eq!(
            s.url_for("check_in"),
            "https://github.com/honoratkablansi/metis/releases/download/team-keys-v1/check_in.prover"
        );
        s.url = "https://example.org/keys/".into();
        assert_eq!(s.url_for("adopt"), "https://example.org/keys/adopt.prover");
    }

    /// A key that isn't the pinned one is refused, wherever it comes from;
    /// the keys directory is the only place looked at when it's set.
    #[test]
    fn refuses_a_wrong_key() {
        let dir = temp("dir");
        fs::write(dir.join("propose.prover"), b"not a prover key").unwrap();
        let source = Source {
            dir: Some(dir.clone()),
            cache: None,
            url: NOWHERE.into(),
        };
        let err = load_from(&source, "propose").unwrap_err();
        assert!(
            matches!(err.downcast_ref(), Some(Failure::Params(m)) if m.contains("refusing")),
            "{err:#}"
        );
        // Missing from the keys directory: an error, no download.
        assert!(load_from(&source, "approve").is_err());
        // Not a team circuit at all.
        assert!(load_from(&source, "notarize").is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    /// A damaged cached key is removed and fetched again (here the fetch
    /// fails: nothing listens).
    #[test]
    fn a_damaged_cached_key_is_dropped() {
        let cache = temp("cache");
        let cached = cache.join("check_in.prover");
        fs::write(&cached, b"damaged").unwrap();
        let source = Source {
            dir: None,
            cache: Some(cache.clone()),
            url: NOWHERE.into(),
        };
        let err = load_from(&source, "check_in").unwrap_err();
        assert!(format!("{err:#}").contains("can't download"), "{err:#}");
        assert!(!cached.exists());
        fs::remove_dir_all(cache).unwrap();
    }

    /// The real keys, where a developer has them (they're not in git): each
    /// matches its pinned hash and is found through the keys directory and
    /// through the cache.
    #[test]
    fn local_prover_keys_match_their_pins() {
        let dir =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../midnight/team/managed/team/keys");
        if !dir.join("check_in.prover").is_file() {
            eprintln!("no local prover keys in {}: skipped", dir.display());
            return;
        }
        for c in Circuit::ALL {
            let source = Source {
                dir: Some(dir.clone()),
                cache: None,
                url: NOWHERE.into(),
            };
            assert!(load_from(&source, c.name()).is_ok(), "{}", c.name());
        }
        let cache = temp("real");
        fs::copy(dir.join("check_in.prover"), cache.join("check_in.prover")).unwrap();
        let source = Source {
            dir: None,
            cache: Some(cache.clone()),
            url: NOWHERE.into(),
        };
        assert!(load_from(&source, "check_in").is_ok());
        fs::remove_dir_all(cache).unwrap();
    }
}
