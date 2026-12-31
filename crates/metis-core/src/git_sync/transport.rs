//! Remote Git HTTP transports (`doc/GIT-SYNC.md` §4) and keyring token storage.
//!
//! Supports GitHub, GitLab, Gitea/Forgejo/Codeberg, and read-only Raw HTTPS
//! using `ureq` + `base64` (already dependencies of `metis-core`, working on
//! both Desktop and Android without spawning external `git` binaries).

use std::time::Duration;

use anyhow::{Context as _, Result, anyhow, bail};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::git_sync::db::{GitSource, Provider};
use crate::store::Id;

const KEYRING_SERVICE: &str = "dev.metis.Metis";

/// Metadata of a remote Markdown file snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteFileRef {
    pub rel_path: String,
    pub blob_sha: String,
    pub commit_sha: String,
    pub etag: Option<String>,
}

/// Outcome of a conditional pull.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FetchResult {
    NotModified,
    Updated {
        file: RemoteFileRef,
        content: String,
    },
}

/// Request to update a single remote Markdown file.
#[derive(Clone, Debug)]
pub struct PushRequest {
    pub rel_path: String,
    pub expected_blob_sha: String,
    pub new_content: String,
    pub commit_message: String,
    pub author_name: Option<String>,
    pub author_email: Option<String>,
    pub target_branch: String,
}

/// Outcome of an optimistic-concurrency push.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PushOutcome {
    Pushed {
        new_blob_sha: String,
        new_commit_sha: String,
    },
    /// Remote file moved since `expected_blob_sha`; caller must pull, merge, and retry.
    Conflict,
}

pub trait GitTransport: Send + Sync {
    /// Discover repository files matching `glob` (e.g. `TODO.md`, `*/TODO.md`,
    /// `projects/**/ROADMAP.md`). Non-glob literal paths return `[glob]`.
    fn list_matching_files(&self, glob: &str) -> Result<Vec<String>> {
        let clean = glob.trim().trim_start_matches('/');
        Ok(vec![clean.to_string()])
    }

    fn fetch_file(
        &self,
        rel_path: &str,
        etag: Option<&str>,
        known_sha: Option<&str>,
    ) -> Result<FetchResult>;

    fn push_file(&self, req: &PushRequest) -> Result<PushOutcome>;
}

/// Whether `pattern` contains glob wildcards (`*` or `?`).
pub fn is_glob(pattern: &str) -> bool {
    pattern.contains('*') || pattern.contains('?')
}

/// Match a repository relative path against a glob supporting `*` (single path
/// segment wildcard), `**` (zero or more path segments), and `?` (single char).
pub fn glob_matches(pattern: &str, path: &str) -> bool {
    let pat_segs: Vec<&str> = pattern
        .trim()
        .trim_start_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    let path_segs: Vec<&str> = path
        .trim()
        .trim_start_matches('/')
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    match_segments(&pat_segs, &path_segs)
}

fn match_segments(pat: &[&str], path: &[&str]) -> bool {
    match (pat.first(), path.first()) {
        (None, None) => true,
        (Some(&"**"), _) => {
            match_segments(&pat[1..], path)
                || (!path.is_empty() && match_segments(pat, &path[1..]))
        }
        (Some(p), Some(s)) => match_segment(p, s) && match_segments(&pat[1..], &path[1..]),
        _ => false,
    }
}

fn match_segment(pat: &str, seg: &str) -> bool {
    let p: Vec<char> = pat.chars().collect();
    let s: Vec<char> = seg.chars().collect();
    let (mut pi, mut si) = (0usize, 0usize);
    let mut star_pi: Option<usize> = None;
    let mut star_si = 0usize;
    while si < s.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == s[si]) {
            pi += 1;
            si += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_pi = Some(pi);
            pi += 1;
            star_si = si;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_si += 1;
            si = star_si;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

// ----- Keyring / PlatformVault token custody -------------------------------

pub fn token_account(source_id: Id) -> String {
    format!("git-token-{source_id}")
}

/// Store a personal access token in the OS keyring (or Android Keystore vault).
pub fn store_token(source_id: Id, token: &str) -> Result<String> {
    let token = token.trim();
    if token.is_empty() {
        bail!("git access token cannot be empty");
    }
    let account = token_account(source_id);
    if let Some(vault) = crate::secrets::vault() {
        vault.set(&account, token)?;
        return Ok(account);
    }
    let entry = keyring::Entry::new(KEYRING_SERVICE, &account)
        .map_err(|e| anyhow!("cannot access OS keyring: {e}"))?;
    entry
        .set_password(token)
        .map_err(|e| anyhow!("cannot store git token in OS keyring: {e}"))?;
    Ok(account)
}

/// Load a stored token from the OS keyring (or Android Keystore vault).
pub fn load_token(account: &str) -> Result<Option<String>> {
    if let Some(vault) = crate::secrets::vault() {
        return vault.get(account);
    }
    let entry = keyring::Entry::new(KEYRING_SERVICE, account)
        .map_err(|e| anyhow!("cannot access OS keyring: {e}"))?;
    match entry.get_password() {
        Ok(pw) => Ok(Some(pw)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(anyhow!("cannot read git token from OS keyring: {e}")),
    }
}

/// Remove a stored token from the OS keyring if present.
pub fn delete_token(account: &str) {
    if let Some(vault) = crate::secrets::vault() {
        let _ = vault.set(account, "");
        return;
    }
    if let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, account) {
        let _ = entry.delete_credential();
    }
}

// ----- Provider URL detection & Forge HTTP transport -----------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResolvedProvider {
    Github {
        api_base: String,
        owner: String,
        repo: String,
    },
    Gitlab {
        api_base: String,
        project_path: String,
    },
    Forgejo {
        api_base: String,
        owner: String,
        repo: String,
    },
    Raw {
        url: String,
    },
    NativeGit {
        remote_url: String,
        is_duskforge: bool,
    },
}

/// Whether `url` uses SCP-style SSH syntax (`git@host:owner/repo.git`).
fn is_scp_ssh_url(url: &str) -> bool {
    if url.contains("://") {
        return false;
    }
    if let Some((left, right)) = url.split_once(':') {
        !left.is_empty() && !left.contains('/') && !right.is_empty()
    } else {
        false
    }
}

/// Resolve a repository URL + provider hint into concrete API/transport coordinates.
pub fn resolve_provider(repo_url: &str, provider: Provider) -> Result<ResolvedProvider> {
    let url = repo_url.trim().trim_end_matches('/');
    if matches!(provider, Provider::Raw) {
        return Ok(ResolvedProvider::Raw {
            url: url.to_string(),
        });
    }
    if matches!(provider, Provider::Git) {
        return Ok(ResolvedProvider::NativeGit {
            remote_url: url.to_string(),
            is_duskforge: false,
        });
    }
    if matches!(provider, Provider::Duskforge) {
        return Ok(ResolvedProvider::NativeGit {
            remote_url: url.to_string(),
            is_duskforge: true,
        });
    }

    // Auto-detect SSH, local file://, and Duskforge remotes.
    if url.starts_with("dusk://") || url.to_ascii_lowercase().contains("duskforge") {
        return Ok(ResolvedProvider::NativeGit {
            remote_url: url.to_string(),
            is_duskforge: true,
        });
    }
    if is_scp_ssh_url(url) || url.starts_with("ssh://") || url.starts_with("file://") {
        return Ok(ResolvedProvider::NativeGit {
            remote_url: url.to_string(),
            is_duskforge: false,
        });
    }

    let (scheme, rest) = url.split_once("://").ok_or_else(|| {
        anyhow!(
            "repository URL must use https://, ssh://, git@host:owner/repo.git, dusk://, or file://: “{url}”"
        )
    })?;
    if scheme != "https" && scheme != "http" {
        bail!("unsupported URL scheme “{scheme}”");
    }
    let (host, path_raw) = rest
        .split_once('/')
        .ok_or_else(|| anyhow!("repository URL is missing owner/repo path: “{url}”"))?;
    let host_lower = host.to_ascii_lowercase();
    let clean_path = path_raw.trim_end_matches('/').trim_end_matches(".git");
    let origin = format!("{scheme}://{host}");

    let effective = match provider {
        Provider::Auto => {
            if host_lower == "github.com" || host_lower == "api.github.com" {
                Provider::Github
            } else if host_lower == "raw.githubusercontent.com" {
                Provider::Raw
            } else if host_lower.contains("gitlab") {
                Provider::Gitlab
            } else if host_lower == "codeberg.org"
                || host_lower.contains("gitea")
                || host_lower.contains("forgejo")
            {
                Provider::Forgejo
            } else if url.ends_with(".git") {
                Provider::Git
            } else {
                bail!(
                    "could not auto-detect git forge for host “{host}”; pass --provider github|gitlab|forgejo|git|duskforge|raw"
                );
            }
        }
        other => other,
    };

    match effective {
        Provider::Raw => Ok(ResolvedProvider::Raw {
            url: url.to_string(),
        }),
        Provider::Git => Ok(ResolvedProvider::NativeGit {
            remote_url: url.to_string(),
            is_duskforge: false,
        }),
        Provider::Duskforge => Ok(ResolvedProvider::NativeGit {
            remote_url: url.to_string(),
            is_duskforge: true,
        }),
        Provider::Github => {
            let (owner, repo) = split_owner_repo(clean_path, url)?;
            let api_base = if host_lower == "github.com" {
                "https://api.github.com".to_string()
            } else if host_lower == "api.github.com" {
                origin
            } else {
                // GitHub Enterprise or local mock server in tests.
                origin
            };
            Ok(ResolvedProvider::Github {
                api_base,
                owner,
                repo,
            })
        }
        Provider::Forgejo => {
            let (owner, repo) = split_owner_repo(clean_path, url)?;
            Ok(ResolvedProvider::Forgejo {
                api_base: origin,
                owner,
                repo,
            })
        }
        Provider::Gitlab => {
            if !clean_path.contains('/') {
                bail!("GitLab repository URL must include namespace/project: “{url}”");
            }
            Ok(ResolvedProvider::Gitlab {
                api_base: origin,
                project_path: clean_path.to_string(),
            })
        }
        Provider::Auto => unreachable!(),
    }
}

fn split_owner_repo(path: &str, full_url: &str) -> Result<(String, String)> {
    let parts: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if parts.len() < 2 {
        bail!("repository URL must contain owner/repo: “{full_url}”");
    }
    Ok((parts[0].to_string(), parts[1].to_string()))
}

fn url_encode_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => {
                use std::fmt::Write as _;
                let _ = write!(out, "%{b:02X}");
            }
        }
    }
    out
}

fn url_encode_path(path: &str) -> String {
    path.trim_start_matches('/')
        .split('/')
        .map(url_encode_component)
        .collect::<Vec<_>>()
        .join("/")
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn http_agent() -> ureq::Agent {
    let cfg = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .http_status_as_error(false)
        .build();
    cfg.into()
}

pub struct ForgeHttpTransport {
    provider: ResolvedProvider,
    branch: String,
    token: Option<String>,
}

impl ForgeHttpTransport {
    pub fn from_source(source: &GitSource, token: Option<String>) -> Result<Self> {
        let provider = resolve_provider(&source.repo_url, source.provider)?;
        Ok(Self {
            provider,
            branch: source.branch.clone(),
            token,
        })
    }

    pub fn new(provider: ResolvedProvider, branch: String, token: Option<String>) -> Self {
        Self {
            provider,
            branch,
            token,
        }
    }
}

impl GitTransport for ForgeHttpTransport {
    fn list_matching_files(&self, glob: &str) -> Result<Vec<String>> {
        let clean = glob.trim().trim_start_matches('/');
        if !is_glob(clean) {
            return Ok(vec![clean.to_string()]);
        }
        let agent = http_agent();
        let all_paths: Vec<String> = match &self.provider {
            ResolvedProvider::Raw { .. } | ResolvedProvider::NativeGit { .. } => {
                bail!("glob listing via ForgeHttpTransport requires an HTTP forge provider");
            }
            ResolvedProvider::Github {
                api_base,
                owner,
                repo,
            } => {
                let url = format!(
                    "{api_base}/repos/{owner}/{repo}/git/trees/{}?recursive=1",
                    url_encode_component(&self.branch)
                );
                let mut req = agent
                    .get(&url)
                    .header("User-Agent", "metis")
                    .header("Accept", "application/vnd.github+json");
                if let Some(tok) = &self.token {
                    req = req.header("Authorization", &format!("Bearer {tok}"));
                }
                let mut resp = req.call().with_context(|| format!("GET {url}"))?;
                let status = resp.status().as_u16();
                if !(200..300).contains(&status) {
                    let msg = resp.body_mut().read_to_string().unwrap_or_default();
                    bail!("GitHub HTTP {status} listing tree: {}", trim_err(&msg));
                }
                let val: Value = resp.body_mut().read_json()?;
                val["tree"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|e| e["type"].as_str() == Some("blob"))
                    .filter_map(|e| e["path"].as_str().map(str::to_string))
                    .collect()
            }
            ResolvedProvider::Forgejo {
                api_base,
                owner,
                repo,
            } => {
                let url = format!(
                    "{api_base}/api/v1/repos/{owner}/{repo}/git/trees/{}?recursive=1",
                    url_encode_component(&self.branch)
                );
                let mut req = agent
                    .get(&url)
                    .header("User-Agent", "metis")
                    .header("Accept", "application/json");
                if let Some(tok) = &self.token {
                    req = req.header("Authorization", &format!("token {tok}"));
                }
                let mut resp = req.call().with_context(|| format!("GET {url}"))?;
                let status = resp.status().as_u16();
                if !(200..300).contains(&status) {
                    let msg = resp.body_mut().read_to_string().unwrap_or_default();
                    bail!("Forgejo HTTP {status} listing tree: {}", trim_err(&msg));
                }
                let val: Value = resp.body_mut().read_json()?;
                val["tree"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|e| e["type"].as_str() == Some("blob"))
                    .filter_map(|e| e["path"].as_str().map(str::to_string))
                    .collect()
            }
            ResolvedProvider::Gitlab {
                api_base,
                project_path,
            } => {
                let url = format!(
                    "{api_base}/api/v4/projects/{}/repository/tree?ref={}&recursive=true&per_page=100",
                    url_encode_component(project_path),
                    url_encode_component(&self.branch)
                );
                let mut req = agent.get(&url).header("User-Agent", "metis");
                if let Some(tok) = &self.token {
                    req = req.header("PRIVATE-TOKEN", tok);
                }
                let mut resp = req.call().with_context(|| format!("GET {url}"))?;
                let status = resp.status().as_u16();
                if !(200..300).contains(&status) {
                    let msg = resp.body_mut().read_to_string().unwrap_or_default();
                    bail!("GitLab HTTP {status} listing tree: {}", trim_err(&msg));
                }
                let val: Value = resp.body_mut().read_json()?;
                val.as_array()
                    .into_iter()
                    .flatten()
                    .filter(|e| e["type"].as_str() == Some("blob"))
                    .filter_map(|e| e["path"].as_str().map(str::to_string))
                    .collect()
            }
        };

        let mut matched: Vec<String> = all_paths
            .into_iter()
            .filter(|p| glob_matches(clean, p))
            .collect();
        matched.sort();
        Ok(matched)
    }

    fn fetch_file(
        &self,
        rel_path: &str,
        etag: Option<&str>,
        known_sha: Option<&str>,
    ) -> Result<FetchResult> {
        let agent = http_agent();
        let clean_rel = rel_path.trim_start_matches('/');

        match &self.provider {
            ResolvedProvider::NativeGit { .. } => {
                bail!("native Git/SSH/Duskforge sources must use NativeGitTransport");
            }
            ResolvedProvider::Raw { url } => {
                let mut req = agent.get(url).header("User-Agent", "metis");
                if let Some(tag) = etag {
                    req = req.header("If-None-Match", tag);
                }
                if let Some(tok) = &self.token {
                    req = req.header("Authorization", &format!("Bearer {tok}"));
                }
                let mut resp = req.call().with_context(|| format!("GET {url}"))?;
                let status = resp.status().as_u16();
                if status == 304 {
                    return Ok(FetchResult::NotModified);
                }
                if !(200..300).contains(&status) {
                    bail!("HTTP {status} fetching {url}");
                }
                let new_etag = resp
                    .headers()
                    .get("etag")
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_string);
                let body = resp.body_mut().read_to_string()?;
                let sha = sha256_hex(body.as_bytes());
                if known_sha == Some(sha.as_str()) {
                    return Ok(FetchResult::NotModified);
                }
                Ok(FetchResult::Updated {
                    file: RemoteFileRef {
                        rel_path: clean_rel.to_string(),
                        blob_sha: sha.clone(),
                        commit_sha: sha,
                        etag: new_etag,
                    },
                    content: body,
                })
            }

            ResolvedProvider::Github {
                api_base,
                owner,
                repo,
            } => {
                let url = format!(
                    "{api_base}/repos/{owner}/{repo}/contents/{}?ref={}",
                    url_encode_path(clean_rel),
                    url_encode_component(&self.branch)
                );
                let mut req = agent
                    .get(&url)
                    .header("User-Agent", "metis")
                    .header("Accept", "application/vnd.github+json");
                if let Some(tag) = etag {
                    req = req.header("If-None-Match", tag);
                }
                if let Some(tok) = &self.token {
                    req = req.header("Authorization", &format!("Bearer {tok}"));
                }
                let mut resp = req.call().with_context(|| format!("GET {url}"))?;
                let status = resp.status().as_u16();
                if status == 304 {
                    return Ok(FetchResult::NotModified);
                }
                if !(200..300).contains(&status) {
                    let msg = resp.body_mut().read_to_string().unwrap_or_default();
                    bail!("GitHub HTTP {status} fetching {clean_rel}: {}", trim_err(&msg));
                }
                let new_etag = resp
                    .headers()
                    .get("etag")
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_string);
                let val: Value = resp.body_mut().read_json()?;
                let blob_sha = val["sha"]
                    .as_str()
                    .ok_or_else(|| anyhow!("GitHub response missing `sha`"))?
                    .to_string();
                if known_sha == Some(blob_sha.as_str()) {
                    return Ok(FetchResult::NotModified);
                }
                let encoded = val["content"]
                    .as_str()
                    .ok_or_else(|| anyhow!("GitHub response missing `content`"))?;
                let content = decode_base64_utf8(encoded)?;
                Ok(FetchResult::Updated {
                    file: RemoteFileRef {
                        rel_path: clean_rel.to_string(),
                        blob_sha: blob_sha.clone(),
                        commit_sha: blob_sha,
                        etag: new_etag,
                    },
                    content,
                })
            }

            ResolvedProvider::Forgejo {
                api_base,
                owner,
                repo,
            } => {
                let url = format!(
                    "{api_base}/api/v1/repos/{owner}/{repo}/contents/{}?ref={}",
                    url_encode_path(clean_rel),
                    url_encode_component(&self.branch)
                );
                let mut req = agent
                    .get(&url)
                    .header("User-Agent", "metis")
                    .header("Accept", "application/json");
                if let Some(tag) = etag {
                    req = req.header("If-None-Match", tag);
                }
                if let Some(tok) = &self.token {
                    req = req.header("Authorization", &format!("token {tok}"));
                }
                let mut resp = req.call().with_context(|| format!("GET {url}"))?;
                let status = resp.status().as_u16();
                if status == 304 {
                    return Ok(FetchResult::NotModified);
                }
                if !(200..300).contains(&status) {
                    let msg = resp.body_mut().read_to_string().unwrap_or_default();
                    bail!("Forgejo HTTP {status} fetching {clean_rel}: {}", trim_err(&msg));
                }
                let new_etag = resp
                    .headers()
                    .get("etag")
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_string);
                let val: Value = resp.body_mut().read_json()?;
                let blob_sha = val["sha"]
                    .as_str()
                    .ok_or_else(|| anyhow!("Forgejo response missing `sha`"))?
                    .to_string();
                if known_sha == Some(blob_sha.as_str()) {
                    return Ok(FetchResult::NotModified);
                }
                let encoded = val["content"]
                    .as_str()
                    .ok_or_else(|| anyhow!("Forgejo response missing `content`"))?;
                let content = decode_base64_utf8(encoded)?;
                Ok(FetchResult::Updated {
                    file: RemoteFileRef {
                        rel_path: clean_rel.to_string(),
                        blob_sha: blob_sha.clone(),
                        commit_sha: blob_sha,
                        etag: new_etag,
                    },
                    content,
                })
            }

            ResolvedProvider::Gitlab {
                api_base,
                project_path,
            } => {
                let url = format!(
                    "{api_base}/api/v4/projects/{}/repository/files/{}?ref={}",
                    url_encode_component(project_path),
                    url_encode_component(clean_rel),
                    url_encode_component(&self.branch)
                );
                let mut req = agent.get(&url).header("User-Agent", "metis");
                if let Some(tag) = etag {
                    req = req.header("If-None-Match", tag);
                }
                if let Some(tok) = &self.token {
                    req = req.header("PRIVATE-TOKEN", tok);
                }
                let mut resp = req.call().with_context(|| format!("GET {url}"))?;
                let status = resp.status().as_u16();
                if status == 304 {
                    return Ok(FetchResult::NotModified);
                }
                if !(200..300).contains(&status) {
                    let msg = resp.body_mut().read_to_string().unwrap_or_default();
                    bail!("GitLab HTTP {status} fetching {clean_rel}: {}", trim_err(&msg));
                }
                let new_etag = resp
                    .headers()
                    .get("etag")
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_string);
                let val: Value = resp.body_mut().read_json()?;
                let blob_sha = val["blob_id"]
                    .as_str()
                    .or_else(|| val["last_commit_id"].as_str())
                    .ok_or_else(|| anyhow!("GitLab response missing `blob_id`"))?
                    .to_string();
                let commit_sha = val["last_commit_id"]
                    .as_str()
                    .unwrap_or(&blob_sha)
                    .to_string();
                if known_sha == Some(blob_sha.as_str()) {
                    return Ok(FetchResult::NotModified);
                }
                let encoded = val["content"]
                    .as_str()
                    .ok_or_else(|| anyhow!("GitLab response missing `content`"))?;
                let content = decode_base64_utf8(encoded)?;
                Ok(FetchResult::Updated {
                    file: RemoteFileRef {
                        rel_path: clean_rel.to_string(),
                        blob_sha,
                        commit_sha,
                        etag: new_etag,
                    },
                    content,
                })
            }
        }
    }

    fn push_file(&self, req: &PushRequest) -> Result<PushOutcome> {
        let agent = http_agent();
        let clean_rel = req.rel_path.trim_start_matches('/');
        let tok = self.token.as_deref().ok_or_else(|| {
            anyhow!("pushing to remote git requires an access token (store one with `--token-stdin`)")
        })?;

        match &self.provider {
            ResolvedProvider::Raw { .. } | ResolvedProvider::NativeGit { .. } => {
                bail!("cannot push to this source via ForgeHttpTransport");
            }

            ResolvedProvider::Github {
                api_base,
                owner,
                repo,
            } => {
                let url = format!(
                    "{api_base}/repos/{owner}/{repo}/contents/{}",
                    url_encode_path(clean_rel)
                );
                let mut payload = json!({
                    "message": req.commit_message,
                    "content": BASE64.encode(req.new_content.as_bytes()),
                    "sha": req.expected_blob_sha,
                    "branch": req.target_branch,
                });
                if let (Some(name), Some(email)) =
                    (req.author_name.as_deref(), req.author_email.as_deref())
                {
                    payload["committer"] = json!({ "name": name, "email": email });
                }
                let mut resp = agent
                    .put(&url)
                    .header("User-Agent", "metis")
                    .header("Accept", "application/vnd.github+json")
                    .header("Authorization", &format!("Bearer {tok}"))
                    .send_json(&payload)
                    .with_context(|| format!("PUT {url}"))?;
                let status = resp.status().as_u16();
                if status == 409 || status == 422 {
                    return Ok(PushOutcome::Conflict);
                }
                if !(200..300).contains(&status) {
                    let msg = resp.body_mut().read_to_string().unwrap_or_default();
                    bail!("GitHub HTTP {status} pushing {clean_rel}: {}", trim_err(&msg));
                }
                let val: Value = resp.body_mut().read_json()?;
                let new_blob_sha = val["content"]["sha"]
                    .as_str()
                    .unwrap_or(&req.expected_blob_sha)
                    .to_string();
                let new_commit_sha = val["commit"]["sha"]
                    .as_str()
                    .unwrap_or(&new_blob_sha)
                    .to_string();
                Ok(PushOutcome::Pushed {
                    new_blob_sha,
                    new_commit_sha,
                })
            }

            ResolvedProvider::Forgejo {
                api_base,
                owner,
                repo,
            } => {
                let url = format!(
                    "{api_base}/api/v1/repos/{owner}/{repo}/contents/{}",
                    url_encode_path(clean_rel)
                );
                let mut payload = json!({
                    "message": req.commit_message,
                    "content": BASE64.encode(req.new_content.as_bytes()),
                    "sha": req.expected_blob_sha,
                    "branch": req.target_branch,
                });
                if let (Some(name), Some(email)) =
                    (req.author_name.as_deref(), req.author_email.as_deref())
                {
                    payload["author"] = json!({ "name": name, "email": email });
                }
                let mut resp = agent
                    .put(&url)
                    .header("User-Agent", "metis")
                    .header("Accept", "application/json")
                    .header("Authorization", &format!("token {tok}"))
                    .send_json(&payload)
                    .with_context(|| format!("PUT {url}"))?;
                let status = resp.status().as_u16();
                if status == 409 || status == 422 {
                    return Ok(PushOutcome::Conflict);
                }
                if !(200..300).contains(&status) {
                    let msg = resp.body_mut().read_to_string().unwrap_or_default();
                    bail!("Forgejo HTTP {status} pushing {clean_rel}: {}", trim_err(&msg));
                }
                let val: Value = resp.body_mut().read_json()?;
                let new_blob_sha = val["content"]["sha"]
                    .as_str()
                    .unwrap_or(&req.expected_blob_sha)
                    .to_string();
                let new_commit_sha = val["commit"]["sha"]
                    .as_str()
                    .unwrap_or(&new_blob_sha)
                    .to_string();
                Ok(PushOutcome::Pushed {
                    new_blob_sha,
                    new_commit_sha,
                })
            }

            ResolvedProvider::Gitlab {
                api_base,
                project_path,
            } => {
                let url = format!(
                    "{api_base}/api/v4/projects/{}/repository/files/{}",
                    url_encode_component(project_path),
                    url_encode_component(clean_rel)
                );
                let mut payload = json!({
                    "branch": req.target_branch,
                    "content": req.new_content,
                    "commit_message": req.commit_message,
                    "last_commit_id": req.expected_blob_sha,
                });
                if let Some(name) = req.author_name.as_deref() {
                    payload["author_name"] = json!(name);
                }
                if let Some(email) = req.author_email.as_deref() {
                    payload["author_email"] = json!(email);
                }
                let mut resp = agent
                    .put(&url)
                    .header("User-Agent", "metis")
                    .header("PRIVATE-TOKEN", tok)
                    .send_json(&payload)
                    .with_context(|| format!("PUT {url}"))?;
                let status = resp.status().as_u16();
                if status == 400 || status == 409 {
                    return Ok(PushOutcome::Conflict);
                }
                if !(200..300).contains(&status) {
                    let msg = resp.body_mut().read_to_string().unwrap_or_default();
                    bail!("GitLab HTTP {status} pushing {clean_rel}: {}", trim_err(&msg));
                }
                let new_sha = sha256_hex(req.new_content.as_bytes());
                Ok(PushOutcome::Pushed {
                    new_blob_sha: new_sha.clone(),
                    new_commit_sha: new_sha,
                })
            }
        }
    }
}

fn decode_base64_utf8(encoded: &str) -> Result<String> {
    let compact: String = encoded.chars().filter(|c| !c.is_whitespace()).collect();
    let bytes = BASE64
        .decode(compact.as_bytes())
        .context("decoding base64 file content from git forge")?;
    String::from_utf8(bytes).context("remote TODO file is not valid UTF-8")
}

fn trim_err(s: &str) -> &str {
    let s = s.trim();
    if s.len() > 240 { &s[..240] } else { s }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_major_forge_urls() {
        assert_eq!(
            resolve_provider("https://github.com/honoratkablansi/metis.git", Provider::Auto)
                .unwrap(),
            ResolvedProvider::Github {
                api_base: "https://api.github.com".into(),
                owner: "honoratkablansi".into(),
                repo: "metis".into(),
            }
        );
        assert_eq!(
            resolve_provider("https://codeberg.org/alice/tasks", Provider::Auto).unwrap(),
            ResolvedProvider::Forgejo {
                api_base: "https://codeberg.org".into(),
                owner: "alice".into(),
                repo: "tasks".into(),
            }
        );
        assert_eq!(
            resolve_provider("https://gitlab.com/team/sub/repo.git", Provider::Auto).unwrap(),
            ResolvedProvider::Gitlab {
                api_base: "https://gitlab.com".into(),
                project_path: "team/sub/repo".into(),
            }
        );
        assert_eq!(
            resolve_provider(
                "https://raw.githubusercontent.com/a/b/main/TODO.md",
                Provider::Auto
            )
            .unwrap(),
            ResolvedProvider::Raw {
                url: "https://raw.githubusercontent.com/a/b/main/TODO.md".into(),
            }
        );
        assert_eq!(
            resolve_provider("git@github.com:honoratkablansi/metis.git", Provider::Auto).unwrap(),
            ResolvedProvider::NativeGit {
                remote_url: "git@github.com:honoratkablansi/metis.git".into(),
                is_duskforge: false,
            }
        );
        assert_eq!(
            resolve_provider("ssh://git@duskforge.local/team/app.git", Provider::Auto).unwrap(),
            ResolvedProvider::NativeGit {
                remote_url: "ssh://git@duskforge.local/team/app.git".into(),
                is_duskforge: true,
            }
        );
    }

    #[test]
    fn glob_matches_single_and_double_wildcards() {
        assert!(glob_matches("TODO.md", "TODO.md"));
        assert!(!glob_matches("TODO.md", "sub/TODO.md"));
        assert!(glob_matches("*/TODO.md", "QuietkeyLabs/TODO.md"));
        assert!(!glob_matches("*/TODO.md", "a/b/TODO.md"));
        assert!(glob_matches("**/TODO.md", "TODO.md"));
        assert!(glob_matches("**/TODO.md", "projects/solutions/metis/TODO.md"));
        assert!(glob_matches("projects/**/ROADMAP.md", "projects/solutions/metis/ROADMAP.md"));
        assert!(!glob_matches("projects/**/ROADMAP.md", "projects/solutions/metis/README.md"));
    }
}
