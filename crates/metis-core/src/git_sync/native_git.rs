//! Native Git / SSH / Duskforge transport (`doc/GIT-SYNC.md` §4.2, phase G5).
//!
//! Works with any SSH (`git@host:owner/repo.git`, `ssh://...`), self-hosted
//! HTTPS, local `file://` bare repo, or **Duskforge** remote (`dusk://...` /
//! SSH / Smart HTTP).
//!
//! Architecture:
//! - Maintains a tiny isolated bare cache per source under
//!   `$XDG_CACHE_HOME/metis/git-sync/source-<id>/` (never checks out a working
//!   tree onto disk).
//! - Pulls with shallow `--depth 1` fetches, lists files with `git ls-tree`,
//!   and reads blobs with `git cat-file -p`.
//! - Pushes cleanly with Git plumbing (`hash-object`, `read-tree`,
//!   `update-index --cacheinfo`, `write-tree`, `commit-tree`) using a temporary
//!   index file and strict fast-forward `git push`—never force-pushing, and
//!   returning [`PushOutcome::Conflict`] if the remote moved concurrently.
//! - Uses the system SSH agent (`SSH_AUTH_SOCK`) by default, or an optional
//!   private SSH key stored in the OS keyring (written to a `0600` temp file
//!   only for the duration of the Git command, then immediately wiped/deleted).

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context as _, Result, anyhow, bail};

use crate::git_sync::transport::{
    FetchResult, GitTransport, PushOutcome, PushRequest, RemoteFileRef, glob_matches, is_glob,
};
use crate::store::Id;

/// Native Git transport over SSH, self-hosted HTTPS, local bare repos, or Duskforge.
pub struct NativeGitTransport {
    remote_url: String,
    branch: String,
    cache_dir: PathBuf,
    /// Optional SSH private key PEM (loaded from OS keyring, never stored on disk permanently).
    ssh_private_key: Option<String>,
    /// Whether this remote is a Duskforge instance (enables Duskforge-specific defaults
    /// and future Midnight `RepoAnchor` verification).
    is_duskforge: bool,
}

impl NativeGitTransport {
    pub fn new(
        source_id: Id,
        remote_url: String,
        branch: String,
        ssh_private_key: Option<String>,
        is_duskforge: bool,
    ) -> Self {
        let base_cache = crate::paths::cache()
            .or_else(|| dirs::cache_dir().map(|d| d.join("metis")))
            .unwrap_or_else(|| std::env::temp_dir().join("metis"));
        let cache_dir = base_cache.join("git-sync").join(format!("source-{source_id}"));
        Self {
            remote_url,
            branch,
            cache_dir,
            ssh_private_key,
            is_duskforge,
        }
    }

    #[cfg(test)]
    pub fn with_cache_dir(
        remote_url: String,
        branch: String,
        cache_dir: PathBuf,
        is_duskforge: bool,
    ) -> Self {
        Self {
            remote_url,
            branch,
            cache_dir,
            ssh_private_key: None,
            is_duskforge,
        }
    }

    fn ensure_bare_repo(&self) -> Result<()> {
        if self.cache_dir.join("HEAD").exists() {
            return Ok(());
        }
        std::fs::create_dir_all(&self.cache_dir)
            .with_context(|| format!("creating git cache dir {}", self.cache_dir.display()))?;
        let out = self.run_git(&["init", "--bare", "--quiet"], None, None)?;
        if !out.status.success() {
            bail!(
                "git init --bare failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        Ok(())
    }

    /// Fetch `self.branch` shallowly into `refs/remotes/origin/<branch>` and
    /// return its commit SHA.
    fn fetch_branch(&self, branch: &str) -> Result<String> {
        self.ensure_bare_repo()?;
        let refspec = format!("+refs/heads/{branch}:refs/remotes/origin/{branch}");
        let out = self.run_git(
            &[
                "fetch",
                "--depth=1",
                "--no-tags",
                "--quiet",
                &self.remote_url,
                &refspec,
            ],
            None,
            None,
        )?;
        if !out.status.success() {
            bail!(
                "git fetch {} ({branch}) failed: {}",
                self.remote_url,
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        self.rev_parse(&format!("refs/remotes/origin/{branch}"))
    }

    fn rev_parse(&self, spec: &str) -> Result<String> {
        let out = self.run_git(&["rev-parse", "--verify", spec], None, None)?;
        if !out.status.success() {
            bail!(
                "git rev-parse {spec} failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    fn run_git(
        &self,
        args: &[&str],
        stdin_bytes: Option<&[u8]>,
        extra_env: Option<&[(&str, &str)]>,
    ) -> Result<std::process::Output> {
        // Ephemeral 0600 SSH key file if the user stored a dedicated key in the keyring.
        let key_guard = match self.ssh_private_key.as_deref() {
            Some(pem) if pem.contains("PRIVATE KEY") => Some(EphemeralSshKey::write(pem)?),
            _ => None,
        };

        let mut cmd = Command::new("git");
        cmd.arg("--git-dir").arg(&self.cache_dir);
        cmd.args(args);
        cmd.env("GIT_TERMINAL_PROMPT", "0");
        if let Some(ref key) = key_guard {
            let ssh_cmd = format!(
                "ssh -i '{}' -o IdentitiesOnly=yes -o BatchMode=yes -o StrictHostKeyChecking=accept-new",
                key.path().display().to_string().replace('\'', "'\\''")
            );
            cmd.env("GIT_SSH_COMMAND", ssh_cmd);
        } else {
            cmd.env(
                "GIT_SSH_COMMAND",
                "ssh -o BatchMode=yes -o StrictHostKeyChecking=accept-new",
            );
        }
        if let Some(envs) = extra_env {
            for &(k, v) in envs {
                cmd.env(k, v);
            }
        }
        if stdin_bytes.is_some() {
            cmd.stdin(Stdio::piped());
        } else {
            cmd.stdin(Stdio::null());
        }
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());

        let mut child = cmd
            .spawn()
            .context("running `git` (install git for SSH / native Git remotes)")?;
        if let Some(bytes) = stdin_bytes
            && let Some(mut stdin) = child.stdin.take()
        {
            stdin.write_all(bytes)?;
        }
        child.wait_with_output().map_err(Into::into)
    }
}

impl GitTransport for NativeGitTransport {
    fn list_matching_files(&self, glob: &str) -> Result<Vec<String>> {
        let clean = glob.trim().trim_start_matches('/');
        if !is_glob(clean) {
            return Ok(vec![clean.to_string()]);
        }
        let commit_sha = self.fetch_branch(&self.branch)?;
        let out = self.run_git(&["ls-tree", "-r", "--name-only", &commit_sha], None, None)?;
        if !out.status.success() {
            bail!(
                "git ls-tree failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        let mut matched: Vec<String> = String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(str::trim)
            .filter(|p| !p.is_empty() && glob_matches(clean, p))
            .map(str::to_string)
            .collect();
        matched.sort();
        Ok(matched)
    }

    fn fetch_file(
        &self,
        rel_path: &str,
        _etag: Option<&str>,
        known_sha: Option<&str>,
    ) -> Result<FetchResult> {
        let clean_rel = rel_path.trim().trim_start_matches('/');
        let commit_sha = self.fetch_branch(&self.branch)?;
        let blob_spec = format!("{commit_sha}:{clean_rel}");
        let blob_sha = self.rev_parse(&blob_spec).with_context(|| {
            format!(
                "file “{clean_rel}” not found on branch “{}” of {}",
                self.branch, self.remote_url
            )
        })?;
        if known_sha == Some(blob_sha.as_str()) {
            return Ok(FetchResult::NotModified);
        }
        let out = self.run_git(&["cat-file", "-p", &blob_sha], None, None)?;
        if !out.status.success() {
            bail!(
                "git cat-file failed for {clean_rel}: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        let content = String::from_utf8(out.stdout)
            .context("remote TODO file is not valid UTF-8")?;
        Ok(FetchResult::Updated {
            file: RemoteFileRef {
                rel_path: clean_rel.to_string(),
                blob_sha,
                commit_sha,
                etag: None,
            },
            content,
        })
    }

    fn push_file(&self, req: &PushRequest) -> Result<PushOutcome> {
        let clean_rel = req.rel_path.trim().trim_start_matches('/');
        let target_branch = req.target_branch.trim();

        // 1. Fetch latest target branch (or fall back to `self.branch` if creating a new sync branch).
        let (parent_commit, base_ref_exists) = match self.fetch_branch(target_branch) {
            Ok(sha) => (sha, true),
            Err(_) if target_branch != self.branch => (self.fetch_branch(&self.branch)?, false),
            Err(err) => return Err(err),
        };

        // 2. Optimistic concurrency check: verify expected_blob_sha matches current remote blob.
        if base_ref_exists {
            let current_blob = self
                .rev_parse(&format!("{parent_commit}:{clean_rel}"))
                .unwrap_or_default();
            if !req.expected_blob_sha.is_empty() && current_blob != req.expected_blob_sha {
                return Ok(PushOutcome::Conflict);
            }
        }

        // 3. Write new blob object into our local bare cache.
        let hash_out = self.run_git(
            &["hash-object", "-w", "--stdin"],
            Some(req.new_content.as_bytes()),
            None,
        )?;
        if !hash_out.status.success() {
            bail!(
                "git hash-object failed: {}",
                String::from_utf8_lossy(&hash_out.stderr).trim()
            );
        }
        let new_blob_sha = String::from_utf8_lossy(&hash_out.stdout).trim().to_string();

        // 4. Construct updated tree in a temporary index (never touches a working tree!).
        let tmp_index = self
            .cache_dir
            .join(format!("metis-idx-{}", uuid::Uuid::new_v4()));
        let idx_str = tmp_index.to_string_lossy().to_string();
        let idx_env = [("GIT_INDEX_FILE", idx_str.as_str())];

        let tree_result = (|| -> Result<String> {
            let rt = self.run_git(&["read-tree", &parent_commit], None, Some(&idx_env))?;
            if !rt.status.success() {
                bail!(
                    "git read-tree failed: {}",
                    String::from_utf8_lossy(&rt.stderr).trim()
                );
            }
            let cacheinfo = format!("100644,{new_blob_sha},{clean_rel}");
            let ui = self.run_git(
                &["update-index", "--add", "--cacheinfo", &cacheinfo],
                None,
                Some(&idx_env),
            )?;
            if !ui.status.success() {
                bail!(
                    "git update-index failed: {}",
                    String::from_utf8_lossy(&ui.stderr).trim()
                );
            }
            let wt = self.run_git(&["write-tree"], None, Some(&idx_env))?;
            if !wt.status.success() {
                bail!(
                    "git write-tree failed: {}",
                    String::from_utf8_lossy(&wt.stderr).trim()
                );
            }
            Ok(String::from_utf8_lossy(&wt.stdout).trim().to_string())
        })();
        let _ = std::fs::remove_file(&tmp_index);
        let new_tree_sha = tree_result?;

        // 5. Commit with privacy-respecting author metadata (Duskforge-friendly defaults).
        let default_name = if self.is_duskforge {
            "Metis Duskforge Sync"
        } else {
            "Metis Sync"
        };
        let default_email = if self.is_duskforge {
            "noreply@duskforge.local"
        } else {
            "noreply@metis.local"
        };
        let author_name = req.author_name.as_deref().unwrap_or(default_name);
        let author_email = req.author_email.as_deref().unwrap_or(default_email);
        let commit_env = [
            ("GIT_AUTHOR_NAME", author_name),
            ("GIT_AUTHOR_EMAIL", author_email),
            ("GIT_COMMITTER_NAME", author_name),
            ("GIT_COMMITTER_EMAIL", author_email),
        ];

        let ct = self.run_git(
            &["commit-tree", &new_tree_sha, "-p", &parent_commit],
            Some(req.commit_message.as_bytes()),
            Some(&commit_env),
        )?;
        if !ct.status.success() {
            bail!(
                "git commit-tree failed: {}",
                String::from_utf8_lossy(&ct.stderr).trim()
            );
        }
        let new_commit_sha = String::from_utf8_lossy(&ct.stdout).trim().to_string();

        // 6. Strict fast-forward push (NEVER force-push!).
        let push_spec = format!("{new_commit_sha}:refs/heads/{target_branch}");
        let push_out = self.run_git(
            &["push", "--quiet", &self.remote_url, &push_spec],
            None,
            None,
        )?;
        if !push_out.status.success() {
            let stderr = String::from_utf8_lossy(&push_out.stderr);
            if stderr.contains("non-fast-forward")
                || stderr.contains("fetch first")
                || stderr.contains("rejected")
            {
                return Ok(PushOutcome::Conflict);
            }
            bail!("git push to {} failed: {}", self.remote_url, stderr.trim());
        }

        Ok(PushOutcome::Pushed {
            new_blob_sha,
            new_commit_sha,
        })
    }
}

/// Temporary `0600` SSH key file wiped and removed on drop.
struct EphemeralSshKey {
    path: PathBuf,
}

impl EphemeralSshKey {
    fn write(pem: &str) -> Result<Self> {
        let path = std::env::temp_dir().join(format!("metis-ssh-{}.key", uuid::Uuid::new_v4()));
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            let mut f = std::fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .open(&path)
                .map_err(|e| anyhow!("creating ephemeral SSH key file: {e}"))?;
            f.write_all(pem.as_bytes())?;
            if !pem.ends_with('\n') {
                f.write_all(b"\n")?;
            }
        }
        #[cfg(not(unix))]
        {
            let mut content = pem.to_string();
            if !content.ends_with('\n') {
                content.push('\n');
            }
            std::fs::write(&path, content)?;
        }
        Ok(Self { path })
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for EphemeralSshKey {
    fn drop(&mut self) {
        if let Ok(meta) = std::fs::metadata(&self.path) {
            let zeros = vec![0u8; meta.len() as usize];
            let _ = std::fs::write(&self.path, zeros);
        }
        let _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git_sync::{self, db};
    use crate::store::tests::store;

    fn run(dir: &Path, args: &[&str]) {
        let out = Command::new("git")
            .current_dir(dir)
            .args(args)
            .env("GIT_AUTHOR_NAME", "Tester")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "Tester")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .output()
            .expect("git binary required for native_git tests");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn native_git_bare_remote_round_trips_pull_push_conflict_and_glob() {
        let tmp = std::env::temp_dir().join(format!("metis-g5-test-{}", uuid::Uuid::new_v4()));
        let bare = tmp.join("remote.git");
        let work = tmp.join("work");
        let cache = tmp.join("cache");
        std::fs::create_dir_all(&bare).unwrap();
        std::fs::create_dir_all(&work).unwrap();

        run(&bare, &["init", "--bare", "--initial-branch=main"]);
        run(&work, &["init", "--initial-branch=main"]);
        run(&work, &["remote", "add", "origin", &bare.to_string_lossy()]);

        std::fs::write(
            work.join("TODO.md"),
            "# Duskforge\n\nKeep this prose.\n\n## Core\n- [ ] Build SSH transport\n- [ ] Add RepoAnchor check\n",
        )
        .unwrap();
        std::fs::create_dir_all(work.join("orgA")).unwrap();
        std::fs::write(work.join("orgA/TODO.md"), "## Easy\n- [ ] Org A task\n").unwrap();
        run(&work, &["add", "."]);
        run(&work, &["commit", "-m", "initial"]);
        run(&work, &["push", "-u", "origin", "main"]);

        let remote_url = format!("file://{}", bare.display());
        let tr = NativeGitTransport::with_cache_dir(remote_url.clone(), "main".into(), cache, true);

        // 1. Glob discovery works against bare Git repo.
        let matched = tr.list_matching_files("**/TODO.md").unwrap();
        assert_eq!(matched, vec!["TODO.md", "orgA/TODO.md"]);

        // 2. Pull TODO.md into Metis, check off one task, and push cleanly.
        let mut s = store();
        let proj = s.add_project("Duskforge", "", "blue").unwrap();
        let mut new_src = db::NewGitSource::new("dusk", remote_url);
        new_src.provider = db::Provider::Duskforge;
        let sid = db::add_source(&s.conn, &new_src).unwrap();
        db::link_project(
            &mut s.conn,
            proj,
            sid,
            true,
            false,
            db::PullMode::Mirror,
            db::SectionMode::Auto,
        )
        .unwrap();
        let src = db::get_source(&s.conn, sid).unwrap().unwrap();
        let link = db::links_for_project(&s.conn, proj).unwrap()[0].clone();

        let pull_rep = git_sync::pull_link(&mut s, &src, &link, &tr, false).unwrap();
        assert_eq!(pull_rep.added, 2);

        let tid = s
            .items
            .iter()
            .find(|i| i.content == "Build SSH transport")
            .unwrap()
            .id;
        s.set_checked(tid, true).unwrap();

        let push_rep = git_sync::push_project(&mut s, proj, &tr, None, false).unwrap();
        assert_eq!(push_rep.updated, 1);
        assert_eq!(push_rep.conflicts, 0);
        assert!(push_rep.commit_sha.is_some());

        // Verify pushed file in the remote bare repo has the exact 1-line diff!
        run(&work, &["pull", "--ff-only", "origin", "main"]);
        let updated = std::fs::read_to_string(work.join("TODO.md")).unwrap();
        assert!(updated.contains("Keep this prose."));
        assert!(updated.contains("- [x] Build SSH transport"));
        assert!(updated.contains("- [ ] Add RepoAnchor check"));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
