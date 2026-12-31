//! SQLite schema and persistence for remote Git TODO sync (`doc/GIT-SYNC.md` §7).
//!
//! Topology:
//! - `git_sources`: global registry of remote Git TODO repositories.
//! - `project_git_links`: many-to-many links between Metis projects and Git
//!   sources. A project may pull from many sources, and a partial unique index
//!   (`idx_project_git_one_push`) guarantees at most ONE push target per project.
//! - `git_source_files`: tracked Markdown files per link, with last synced blob
//!   SHA, ETag, and base content for 3-way merge and minimal-diff patching.
//! - `git_item_map`: per-item provenance, base snapshot, and conflict state.

use anyhow::{Context as _, Result, anyhow, bail};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::store::Id;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    #[default]
    Auto,
    Github,
    Gitlab,
    Forgejo,
    Raw,
    /// Arbitrary native Git remote over SSH (`git@host:org/repo.git`, `ssh://`),
    /// self-hosted Smart HTTP, or local `file://` bare repository (G5).
    Git,
    /// Duskforge Git forge (`dusk://`, SSH, or HTTPS) with Duskforge defaults
    /// and future Midnight `RepoAnchor` verification (G5).
    Duskforge,
}

impl Provider {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Github => "github",
            Self::Gitlab => "gitlab",
            Self::Forgejo => "forgejo",
            Self::Raw => "raw",
            Self::Git => "git",
            Self::Duskforge => "duskforge",
        }
    }

    pub fn parse(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "github" => Ok(Self::Github),
            "gitlab" => Ok(Self::Gitlab),
            "forgejo" | "gitea" | "codeberg" => Ok(Self::Forgejo),
            "raw" => Ok(Self::Raw),
            "git" | "ssh" => Ok(Self::Git),
            "duskforge" | "dusk" => Ok(Self::Duskforge),
            other => bail!(
                "unknown git provider “{other}” (expected auto|github|gitlab|forgejo|raw|git|duskforge)"
            ),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScheduleKind {
    Inherit,
    Manual,
    #[default]
    Daily,
    Interval,
}

impl ScheduleKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Inherit => "inherit",
            Self::Manual => "manual",
            Self::Daily => "daily",
            Self::Interval => "interval",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "inherit" => Self::Inherit,
            "manual" => Self::Manual,
            "interval" => Self::Interval,
            _ => Self::Daily,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PushPolicy {
    #[default]
    OnSchedule,
    Debounced,
    Manual,
}

impl PushPolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OnSchedule => "on_schedule",
            Self::Debounced => "debounced",
            Self::Manual => "manual",
        }
    }

    pub fn parse(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "on_schedule" | "on-schedule" | "schedule" => Ok(Self::OnSchedule),
            "debounced" | "auto" => Ok(Self::Debounced),
            "manual" => Ok(Self::Manual),
            other => bail!("unknown push policy “{other}” (expected on-schedule|debounced|manual)"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConflictPolicy {
    #[default]
    Ask,
    RemoteWins,
    LocalWins,
}

impl ConflictPolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ask => "ask",
            Self::RemoteWins => "remote_wins",
            Self::LocalWins => "local_wins",
        }
    }

    pub fn parse(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "ask" => Ok(Self::Ask),
            "remote_wins" | "remote-wins" | "remote" => Ok(Self::RemoteWins),
            "local_wins" | "local-wins" | "local" => Ok(Self::LocalWins),
            other => bail!("unknown conflict policy “{other}” (expected ask|remote-wins|local-wins)"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteDeletePolicy {
    #[default]
    ArchiveSection,
    Complete,
    Delete,
}

impl RemoteDeletePolicy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ArchiveSection => "archive_section",
            Self::Complete => "complete",
            Self::Delete => "delete",
        }
    }

    pub fn parse(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "archive_section" | "archive-section" | "archive" => Ok(Self::ArchiveSection),
            "complete" => Ok(Self::Complete),
            "delete" => Ok(Self::Delete),
            other => bail!(
                "unknown remote delete policy “{other}” (expected archive|complete|delete)"
            ),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PullMode {
    #[default]
    Mirror,
    Append,
}

impl PullMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Mirror => "mirror",
            Self::Append => "append",
        }
    }

    pub fn parse(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "mirror" => Ok(Self::Mirror),
            "append" => Ok(Self::Append),
            other => bail!("unknown pull mode “{other}” (expected mirror|append)"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SectionMode {
    #[default]
    Auto,
    Prefix,
    SingleSection,
    Merge,
}

impl SectionMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Prefix => "prefix",
            Self::SingleSection => "single_section",
            Self::Merge => "merge",
        }
    }

    pub fn parse(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "prefix" => Ok(Self::Prefix),
            "single_section" | "single-section" | "single" => Ok(Self::SingleSection),
            "merge" => Ok(Self::Merge),
            other => bail!("unknown section mode “{other}” (expected auto|prefix|single|merge)"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitSource {
    pub id: Id,
    pub name: String,
    pub repo_url: String,
    pub provider: Provider,
    pub branch: String,
    pub push_branch: Option<String>,
    pub path_glob: String,
    pub schedule_kind: ScheduleKind,
    pub daily_time: String,
    pub interval_mins: u32,
    pub push_policy: PushPolicy,
    pub push_debounce_secs: u32,
    pub conflict_policy: ConflictPolicy,
    pub remote_delete_policy: RemoteDeletePolicy,
    pub parse_inline_meta: bool,
    pub use_anchors: bool,
    pub commit_author_name: Option<String>,
    pub commit_author_email: Option<String>,
    pub commit_template: String,
    pub keyring_ref: Option<String>,
    pub enabled: bool,
    pub last_synced_at: Option<String>,
    pub last_error: Option<String>,
}

impl GitSource {
    /// Target branch for pushes (`push_branch` if set, otherwise `branch`).
    pub fn effective_push_branch(&self) -> &str {
        self.push_branch
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(&self.branch)
    }
}

#[derive(Clone, Debug)]
pub struct NewGitSource {
    pub name: String,
    pub repo_url: String,
    pub provider: Provider,
    pub branch: String,
    pub push_branch: Option<String>,
    pub path_glob: String,
    pub schedule_kind: ScheduleKind,
    pub daily_time: String,
    pub interval_mins: u32,
    pub push_policy: PushPolicy,
    pub push_debounce_secs: u32,
    pub conflict_policy: ConflictPolicy,
    pub remote_delete_policy: RemoteDeletePolicy,
    pub parse_inline_meta: bool,
    pub use_anchors: bool,
    pub commit_author_name: Option<String>,
    pub commit_author_email: Option<String>,
    pub commit_template: String,
    pub keyring_ref: Option<String>,
}

impl NewGitSource {
    pub fn new(name: impl Into<String>, repo_url: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            repo_url: repo_url.into(),
            provider: Provider::Auto,
            branch: "main".into(),
            push_branch: None,
            path_glob: "TODO.md".into(),
            schedule_kind: ScheduleKind::Daily,
            daily_time: "00:00".into(),
            interval_mins: 60,
            push_policy: PushPolicy::OnSchedule,
            push_debounce_secs: 30,
            conflict_policy: ConflictPolicy::Ask,
            remote_delete_policy: RemoteDeletePolicy::ArchiveSection,
            parse_inline_meta: false,
            use_anchors: false,
            commit_author_name: None,
            commit_author_email: None,
            commit_template: "docs(todo): {summary}".into(),
            keyring_ref: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectGitLink {
    pub id: Id,
    pub project_id: Id,
    pub source_id: Id,
    pub can_push: bool,
    pub pull_mode: PullMode,
    pub section_mode: SectionMode,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitSourceFile {
    pub id: Id,
    pub link_id: Id,
    pub rel_path: String,
    pub subproject_id: Option<Id>,
    pub base_blob_sha: Option<String>,
    pub base_commit_sha: Option<String>,
    pub etag: Option<String>,
    pub base_content: Option<String>,
    pub dirty: bool,
    pub last_pulled_at: Option<String>,
    pub last_pushed_at: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitItemMap {
    pub item_id: Id,
    pub file_id: Id,
    pub task_key: String,
    pub base_line: Option<usize>,
    pub base_title: String,
    pub base_checked: bool,
    pub base_in_prog: bool,
    pub base_section: Option<String>,
    pub conflict_state: Option<String>,
    pub remote_title: Option<String>,
    pub remote_checked: Option<bool>,
}

pub fn migrate(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS git_sources (
            id                      INTEGER PRIMARY KEY,
            name                    TEXT NOT NULL UNIQUE,
            repo_url                TEXT NOT NULL,
            provider                TEXT NOT NULL DEFAULT 'auto',
            branch                  TEXT NOT NULL DEFAULT 'main',
            push_branch             TEXT,
            path_glob               TEXT NOT NULL DEFAULT 'TODO.md',
            schedule_kind           TEXT NOT NULL DEFAULT 'daily'
                                      CHECK (schedule_kind IN ('inherit', 'manual', 'daily', 'interval')),
            daily_time              TEXT NOT NULL DEFAULT '00:00',
            interval_mins           INTEGER NOT NULL DEFAULT 60,
            push_policy             TEXT NOT NULL DEFAULT 'on_schedule'
                                      CHECK (push_policy IN ('on_schedule', 'debounced', 'manual')),
            push_debounce_secs      INTEGER NOT NULL DEFAULT 30,
            conflict_policy         TEXT NOT NULL DEFAULT 'ask'
                                      CHECK (conflict_policy IN ('ask', 'remote_wins', 'local_wins')),
            remote_delete_policy    TEXT NOT NULL DEFAULT 'archive_section'
                                      CHECK (remote_delete_policy IN ('archive_section', 'complete', 'delete')),
            parse_inline_meta       INTEGER NOT NULL DEFAULT 0,
            use_anchors             INTEGER NOT NULL DEFAULT 0,
            commit_author_name      TEXT,
            commit_author_email     TEXT,
            commit_template         TEXT NOT NULL DEFAULT 'docs(todo): {summary}',
            keyring_ref             TEXT,
            enabled                 INTEGER NOT NULL DEFAULT 1,
            last_synced_at          TEXT,
            last_error              TEXT
        );

        CREATE TABLE IF NOT EXISTS project_git_links (
            id            INTEGER PRIMARY KEY,
            project_id    INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
            source_id     INTEGER NOT NULL REFERENCES git_sources(id) ON DELETE CASCADE,
            can_push      INTEGER NOT NULL DEFAULT 0 CHECK (can_push IN (0, 1)),
            pull_mode     TEXT NOT NULL DEFAULT 'mirror' CHECK (pull_mode IN ('mirror', 'append')),
            section_mode  TEXT NOT NULL DEFAULT 'auto'
                            CHECK (section_mode IN ('auto', 'prefix', 'single_section', 'merge')),
            enabled       INTEGER NOT NULL DEFAULT 1,
            UNIQUE (project_id, source_id)
        );

        CREATE UNIQUE INDEX IF NOT EXISTS idx_project_git_one_push
            ON project_git_links(project_id)
            WHERE can_push = 1;

        CREATE TABLE IF NOT EXISTS git_source_files (
            id              INTEGER PRIMARY KEY,
            link_id         INTEGER NOT NULL REFERENCES project_git_links(id) ON DELETE CASCADE,
            rel_path        TEXT NOT NULL,
            subproject_id   INTEGER REFERENCES projects(id) ON DELETE SET NULL,
            base_blob_sha   TEXT,
            base_commit_sha TEXT,
            etag            TEXT,
            base_content    TEXT,
            dirty           INTEGER NOT NULL DEFAULT 0,
            last_pulled_at  TEXT,
            last_pushed_at  TEXT,
            UNIQUE (link_id, rel_path)
        );

        CREATE TABLE IF NOT EXISTS git_item_map (
            item_id        INTEGER PRIMARY KEY REFERENCES items(id) ON DELETE CASCADE,
            file_id        INTEGER NOT NULL REFERENCES git_source_files(id) ON DELETE CASCADE,
            task_key       TEXT NOT NULL,
            base_line      INTEGER,
            base_title     TEXT NOT NULL,
            base_checked   INTEGER NOT NULL,
            base_in_prog   INTEGER NOT NULL DEFAULT 0,
            base_section   TEXT,
            conflict_state TEXT CHECK (conflict_state IS NULL OR conflict_state = 'pending'),
            remote_title   TEXT,
            remote_checked INTEGER
        );",
    )
    .context("migrating git_sync tables")?;
    Ok(())
}

fn read_source(r: &rusqlite::Row<'_>) -> rusqlite::Result<GitSource> {
    let provider_s: String = r.get(3)?;
    let sched_s: String = r.get(7)?;
    let push_s: String = r.get(10)?;
    let conflict_s: String = r.get(12)?;
    let del_s: String = r.get(13)?;
    Ok(GitSource {
        id: r.get(0)?,
        name: r.get(1)?,
        repo_url: r.get(2)?,
        provider: Provider::parse(&provider_s).unwrap_or(Provider::Auto),
        branch: r.get(4)?,
        push_branch: r.get(5)?,
        path_glob: r.get(6)?,
        schedule_kind: ScheduleKind::parse(&sched_s),
        daily_time: r.get(8)?,
        interval_mins: r.get::<_, i64>(9)?.max(1) as u32,
        push_policy: PushPolicy::parse(&push_s).unwrap_or(PushPolicy::OnSchedule),
        push_debounce_secs: r.get::<_, i64>(11)?.max(0) as u32,
        conflict_policy: ConflictPolicy::parse(&conflict_s).unwrap_or(ConflictPolicy::Ask),
        remote_delete_policy: RemoteDeletePolicy::parse(&del_s)
            .unwrap_or(RemoteDeletePolicy::ArchiveSection),
        parse_inline_meta: r.get::<_, i64>(14)? != 0,
        use_anchors: r.get::<_, i64>(15)? != 0,
        commit_author_name: r.get(16)?,
        commit_author_email: r.get(17)?,
        commit_template: r.get(18)?,
        keyring_ref: r.get(19)?,
        enabled: r.get::<_, i64>(20)? != 0,
        last_synced_at: r.get(21)?,
        last_error: r.get(22)?,
    })
}

const SOURCE_COLS: &str = "id, name, repo_url, provider, branch, push_branch, path_glob,
    schedule_kind, daily_time, interval_mins, push_policy, push_debounce_secs,
    conflict_policy, remote_delete_policy, parse_inline_meta, use_anchors,
    commit_author_name, commit_author_email, commit_template, keyring_ref,
    enabled, last_synced_at, last_error";

pub fn add_source(conn: &Connection, src: &NewGitSource) -> Result<Id> {
    let name = src.name.trim();
    if name.is_empty() {
        bail!("git source name cannot be empty");
    }
    let url = src.repo_url.trim();
    if url.is_empty() {
        bail!("git source repository URL cannot be empty");
    }
    conn.execute(
        "INSERT INTO git_sources (
            name, repo_url, provider, branch, push_branch, path_glob,
            schedule_kind, daily_time, interval_mins, push_policy, push_debounce_secs,
            conflict_policy, remote_delete_policy, parse_inline_meta, use_anchors,
            commit_author_name, commit_author_email, commit_template, keyring_ref
         ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19)",
        params![
            name,
            url,
            src.provider.as_str(),
            src.branch.trim(),
            src.push_branch.as_deref().map(str::trim).filter(|s| !s.is_empty()),
            src.path_glob.trim(),
            src.schedule_kind.as_str(),
            src.daily_time.trim(),
            src.interval_mins as i64,
            src.push_policy.as_str(),
            src.push_debounce_secs as i64,
            src.conflict_policy.as_str(),
            src.remote_delete_policy.as_str(),
            src.parse_inline_meta as i64,
            src.use_anchors as i64,
            src.commit_author_name.as_deref(),
            src.commit_author_email.as_deref(),
            src.commit_template.trim(),
            src.keyring_ref.as_deref(),
        ],
    )
    .with_context(|| format!("adding git source “{name}”"))?;
    Ok(conn.last_insert_rowid())
}

pub fn list_sources(conn: &Connection) -> Result<Vec<GitSource>> {
    let mut stmt = conn.prepare(&format!("SELECT {SOURCE_COLS} FROM git_sources ORDER BY name COLLATE NOCASE"))?;
    let rows = stmt.query_map([], read_source)?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn get_source(conn: &Connection, id: Id) -> Result<Option<GitSource>> {
    conn.query_row(
        &format!("SELECT {SOURCE_COLS} FROM git_sources WHERE id=?1"),
        [id],
        read_source,
    )
    .optional()
    .map_err(Into::into)
}

pub fn find_source(conn: &Connection, key: &str) -> Result<GitSource> {
    if let Ok(id) = key.parse::<Id>()
        && let Some(src) = get_source(conn, id)?
    {
        return Ok(src);
    }
    conn.query_row(
        &format!("SELECT {SOURCE_COLS} FROM git_sources WHERE name = ?1 COLLATE NOCASE"),
        [key.trim()],
        read_source,
    )
    .optional()?
    .ok_or_else(|| anyhow!("no git source named “{key}” (see `metis git source list`)"))
}

pub fn set_source_keyring_ref(conn: &Connection, id: Id, keyring_ref: Option<&str>) -> Result<()> {
    conn.execute(
        "UPDATE git_sources SET keyring_ref=?2 WHERE id=?1",
        params![id, keyring_ref],
    )?;
    Ok(())
}

pub fn update_source_schedule(
    conn: &Connection,
    id: Id,
    kind: ScheduleKind,
    daily_time: &str,
    interval_mins: u32,
) -> Result<()> {
    conn.execute(
        "UPDATE git_sources SET schedule_kind=?2, daily_time=?3, interval_mins=?4 WHERE id=?1",
        params![id, kind.as_str(), daily_time, interval_mins as i64],
    )?;
    Ok(())
}

pub fn record_source_sync(
    conn: &Connection,
    id: Id,
    synced_at: Option<&str>,
    error: Option<&str>,
) -> Result<()> {
    match synced_at {
        Some(ts) => {
            conn.execute(
                "UPDATE git_sources SET last_synced_at=?2, last_error=?3 WHERE id=?1",
                params![id, ts, error],
            )?;
        }
        None => {
            conn.execute(
                "UPDATE git_sources SET last_error=?2 WHERE id=?1",
                params![id, error],
            )?;
        }
    }
    Ok(())
}

pub fn remove_source(conn: &Connection, id: Id) -> Result<()> {
    conn.execute("DELETE FROM git_sources WHERE id=?1", [id])?;
    Ok(())
}

fn read_link(r: &rusqlite::Row<'_>) -> rusqlite::Result<ProjectGitLink> {
    let pull_s: String = r.get(4)?;
    let sec_s: String = r.get(5)?;
    Ok(ProjectGitLink {
        id: r.get(0)?,
        project_id: r.get(1)?,
        source_id: r.get(2)?,
        can_push: r.get::<_, i64>(3)? != 0,
        pull_mode: PullMode::parse(&pull_s).unwrap_or(PullMode::Mirror),
        section_mode: SectionMode::parse(&sec_s).unwrap_or(SectionMode::Auto),
        enabled: r.get::<_, i64>(6)? != 0,
    })
}

/// Associate `source_id` with `project_id`.
///
/// If `can_push` is true:
/// - When `replace_existing_push` is true, any previous push target on
///   `project_id` is atomically demoted to pull-only.
/// - When `replace_existing_push` is false, attempting to set a second push
///   target on the same project fails (enforced by `idx_project_git_one_push`).
pub fn link_project(
    conn: &mut Connection,
    project_id: Id,
    source_id: Id,
    can_push: bool,
    replace_existing_push: bool,
    pull_mode: PullMode,
    section_mode: SectionMode,
) -> Result<Id> {
    let tx = conn.transaction()?;
    if can_push && replace_existing_push {
        tx.execute(
            "UPDATE project_git_links SET can_push=0 WHERE project_id=?1 AND source_id!=?2 AND can_push=1",
            params![project_id, source_id],
        )?;
    }
    let existing: Option<Id> = tx
        .query_row(
            "SELECT id FROM project_git_links WHERE project_id=?1 AND source_id=?2",
            params![project_id, source_id],
            |r| r.get(0),
        )
        .optional()?;
    let link_id = if let Some(id) = existing {
        tx.execute(
            "UPDATE project_git_links SET can_push=?2, pull_mode=?3, section_mode=?4, enabled=1 WHERE id=?1",
            params![id, can_push as i64, pull_mode.as_str(), section_mode.as_str()],
        )
        .map_err(|e| map_one_push_err(e, project_id))?;
        id
    } else {
        tx.execute(
            "INSERT INTO project_git_links (project_id, source_id, can_push, pull_mode, section_mode)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                project_id,
                source_id,
                can_push as i64,
                pull_mode.as_str(),
                section_mode.as_str(),
            ],
        )
        .map_err(|e| map_one_push_err(e, project_id))?;
        tx.last_insert_rowid()
    };
    tx.commit()?;
    Ok(link_id)
}

fn map_one_push_err(err: rusqlite::Error, project_id: Id) -> anyhow::Error {
    let msg = err.to_string();
    if msg.contains("idx_project_git_one_push")
        || msg.contains("UNIQUE constraint failed: project_git_links.project_id")
    {
        anyhow!(
            "project {project_id} already has a push target (a project can push to at most one git TODO repo; use `set-push` or `--replace-push` to switch it)"
        )
    } else {
        err.into()
    }
}

/// Set or clear the single push target on `project_id`.
///
/// If `source_id` is `Some(sid)`, that source must already be linked to
/// `project_id`; any previous push target on `project_id` is demoted to
/// pull-only in the same transaction.
pub fn set_project_push_target(
    conn: &mut Connection,
    project_id: Id,
    source_id: Option<Id>,
) -> Result<()> {
    let tx = conn.transaction()?;
    if let Some(sid) = source_id {
        let exists: bool = tx
            .prepare("SELECT 1 FROM project_git_links WHERE project_id=?1 AND source_id=?2")?
            .exists(params![project_id, sid])?;
        if !exists {
            bail!("git source {sid} is not linked to project {project_id}");
        }
    }
    tx.execute(
        "UPDATE project_git_links SET can_push=0 WHERE project_id=?1 AND can_push=1",
        [project_id],
    )?;
    if let Some(sid) = source_id {
        tx.execute(
            "UPDATE project_git_links SET can_push=1 WHERE project_id=?1 AND source_id=?2",
            params![project_id, sid],
        )?;
    }
    tx.commit()?;
    Ok(())
}

pub fn unlink_project(conn: &Connection, project_id: Id, source_id: Id) -> Result<bool> {
    let n = conn.execute(
        "DELETE FROM project_git_links WHERE project_id=?1 AND source_id=?2",
        params![project_id, source_id],
    )?;
    Ok(n > 0)
}

pub fn links_for_project(conn: &Connection, project_id: Id) -> Result<Vec<ProjectGitLink>> {
    let mut stmt = conn.prepare(
        "SELECT id, project_id, source_id, can_push, pull_mode, section_mode, enabled
         FROM project_git_links WHERE project_id=?1 ORDER BY can_push DESC, id",
    )?;
    let rows = stmt
        .query_map([project_id], read_link)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn links_for_source(conn: &Connection, source_id: Id) -> Result<Vec<ProjectGitLink>> {
    let mut stmt = conn.prepare(
        "SELECT id, project_id, source_id, can_push, pull_mode, section_mode, enabled
         FROM project_git_links WHERE source_id=?1 ORDER BY id",
    )?;
    let rows = stmt
        .query_map([source_id], read_link)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn all_links(conn: &Connection) -> Result<Vec<ProjectGitLink>> {
    let mut stmt = conn.prepare(
        "SELECT id, project_id, source_id, can_push, pull_mode, section_mode, enabled
         FROM project_git_links ORDER BY project_id, can_push DESC, id",
    )?;
    let rows = stmt
        .query_map([], read_link)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn push_link_for_project(
    conn: &Connection,
    project_id: Id,
) -> Result<Option<ProjectGitLink>> {
    conn.query_row(
        "SELECT id, project_id, source_id, can_push, pull_mode, section_mode, enabled
         FROM project_git_links WHERE project_id=?1 AND can_push=1 AND enabled=1",
        [project_id],
        read_link,
    )
    .optional()
    .map_err(Into::into)
}

fn read_file(r: &rusqlite::Row<'_>) -> rusqlite::Result<GitSourceFile> {
    Ok(GitSourceFile {
        id: r.get(0)?,
        link_id: r.get(1)?,
        rel_path: r.get(2)?,
        subproject_id: r.get(3)?,
        base_blob_sha: r.get(4)?,
        base_commit_sha: r.get(5)?,
        etag: r.get(6)?,
        base_content: r.get(7)?,
        dirty: r.get::<_, i64>(8)? != 0,
        last_pulled_at: r.get(9)?,
        last_pushed_at: r.get(10)?,
    })
}

pub fn get_or_create_file(conn: &Connection, link_id: Id, rel_path: &str) -> Result<GitSourceFile> {
    conn.execute(
        "INSERT OR IGNORE INTO git_source_files (link_id, rel_path) VALUES (?1, ?2)",
        params![link_id, rel_path],
    )?;
    conn.query_row(
        "SELECT id, link_id, rel_path, subproject_id, base_blob_sha, base_commit_sha,
                etag, base_content, dirty, last_pulled_at, last_pushed_at
         FROM git_source_files WHERE link_id=?1 AND rel_path=?2",
        params![link_id, rel_path],
        read_file,
    )
    .map_err(Into::into)
}

pub fn files_for_link(conn: &Connection, link_id: Id) -> Result<Vec<GitSourceFile>> {
    let mut stmt = conn.prepare(
        "SELECT id, link_id, rel_path, subproject_id, base_blob_sha, base_commit_sha,
                etag, base_content, dirty, last_pulled_at, last_pushed_at
         FROM git_source_files WHERE link_id=?1 ORDER BY rel_path",
    )?;
    let rows = stmt
        .query_map([link_id], read_file)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn update_file_after_pull(
    conn: &Connection,
    file_id: Id,
    blob_sha: &str,
    commit_sha: &str,
    etag: Option<&str>,
    content: &str,
    pulled_at: &str,
) -> Result<()> {
    conn.execute(
        "UPDATE git_source_files
         SET base_blob_sha=?2, base_commit_sha=?3, etag=?4, base_content=?5, last_pulled_at=?6
         WHERE id=?1",
        params![file_id, blob_sha, commit_sha, etag, content, pulled_at],
    )?;
    Ok(())
}

pub fn update_file_after_push(
    conn: &Connection,
    file_id: Id,
    blob_sha: &str,
    commit_sha: &str,
    content: &str,
    pushed_at: &str,
) -> Result<()> {
    conn.execute(
        "UPDATE git_source_files
         SET base_blob_sha=?2, base_commit_sha=?3, etag=NULL, base_content=?4, dirty=0, last_pushed_at=?5
         WHERE id=?1",
        params![file_id, blob_sha, commit_sha, content, pushed_at],
    )?;
    Ok(())
}

fn read_item_map(r: &rusqlite::Row<'_>) -> rusqlite::Result<GitItemMap> {
    Ok(GitItemMap {
        item_id: r.get(0)?,
        file_id: r.get(1)?,
        task_key: r.get(2)?,
        base_line: r.get::<_, Option<i64>>(3)?.map(|n| n.max(0) as usize),
        base_title: r.get(4)?,
        base_checked: r.get::<_, i64>(5)? != 0,
        base_in_prog: r.get::<_, i64>(6)? != 0,
        base_section: r.get(7)?,
        conflict_state: r.get(8)?,
        remote_title: r.get(9)?,
        remote_checked: r.get::<_, Option<i64>>(10)?.map(|v| v != 0),
    })
}

pub fn upsert_item_map(conn: &Connection, m: &GitItemMap) -> Result<()> {
    conn.execute(
        "INSERT INTO git_item_map (
            item_id, file_id, task_key, base_line, base_title, base_checked,
            base_in_prog, base_section, conflict_state, remote_title, remote_checked
         ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)
         ON CONFLICT(item_id) DO UPDATE SET
            file_id=excluded.file_id,
            task_key=excluded.task_key,
            base_line=excluded.base_line,
            base_title=excluded.base_title,
            base_checked=excluded.base_checked,
            base_in_prog=excluded.base_in_prog,
            base_section=excluded.base_section,
            conflict_state=excluded.conflict_state,
            remote_title=excluded.remote_title,
            remote_checked=excluded.remote_checked",
        params![
            m.item_id,
            m.file_id,
            m.task_key,
            m.base_line.map(|n| n as i64),
            m.base_title,
            m.base_checked as i64,
            m.base_in_prog as i64,
            m.base_section.as_deref(),
            m.conflict_state.as_deref(),
            m.remote_title.as_deref(),
            m.remote_checked.map(|b| b as i64),
        ],
    )?;
    Ok(())
}

pub fn item_maps_for_file(conn: &Connection, file_id: Id) -> Result<Vec<GitItemMap>> {
    let mut stmt = conn.prepare(
        "SELECT item_id, file_id, task_key, base_line, base_title, base_checked,
                base_in_prog, base_section, conflict_state, remote_title, remote_checked
         FROM git_item_map WHERE file_id=?1 ORDER BY base_line, item_id",
    )?;
    let rows = stmt
        .query_map([file_id], read_item_map)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn mapped_item_ids_for_project(conn: &Connection, project_id: Id) -> Result<Vec<(Id, Id)>> {
    let mut stmt = conn.prepare(
        "SELECT m.item_id, m.file_id
         FROM git_item_map m
         JOIN items i ON i.id = m.item_id
         WHERE i.project_id = ?1",
    )?;
    let rows = stmt
        .query_map([project_id], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub fn delete_item_map(conn: &Connection, item_id: Id) -> Result<()> {
    conn.execute("DELETE FROM git_item_map WHERE item_id=?1", [item_id])?;
    Ok(())
}

/// Full Git provenance for a single task (used by the Details panel & Android).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemProvenance {
    pub source_id: Id,
    pub source_name: String,
    pub repo_url: String,
    pub branch: String,
    pub rel_path: String,
    pub can_push: bool,
    pub map: GitItemMap,
}

pub fn item_provenance(conn: &Connection, item_id: Id) -> Result<Option<ItemProvenance>> {
    conn.query_row(
        "SELECT s.id, s.name, s.repo_url, s.branch, f.rel_path, l.can_push,
                m.item_id, m.file_id, m.task_key, m.base_line, m.base_title,
                m.base_checked, m.base_in_prog, m.base_section,
                m.conflict_state, m.remote_title, m.remote_checked
         FROM git_item_map m
         JOIN git_source_files f ON f.id = m.file_id
         JOIN project_git_links l ON l.id = f.link_id
         JOIN git_sources s ON s.id = l.source_id
         WHERE m.item_id = ?1",
        [item_id],
        |r| {
            Ok(ItemProvenance {
                source_id: r.get(0)?,
                source_name: r.get(1)?,
                repo_url: r.get(2)?,
                branch: r.get(3)?,
                rel_path: r.get(4)?,
                can_push: r.get::<_, i64>(5)? != 0,
                map: GitItemMap {
                    item_id: r.get(6)?,
                    file_id: r.get(7)?,
                    task_key: r.get(8)?,
                    base_line: r.get::<_, Option<i64>>(9)?.map(|n| n.max(0) as usize),
                    base_title: r.get(10)?,
                    base_checked: r.get::<_, i64>(11)? != 0,
                    base_in_prog: r.get::<_, i64>(12)? != 0,
                    base_section: r.get(13)?,
                    conflict_state: r.get(14)?,
                    remote_title: r.get(15)?,
                    remote_checked: r.get::<_, Option<i64>>(16)?.map(|v| v != 0),
                },
            })
        },
    )
    .optional()
    .map_err(Into::into)
}

/// Number of items in `project_id` currently waiting on manual conflict resolution.
pub fn pending_conflicts_for_project(conn: &Connection, project_id: Id) -> Result<usize> {
    let n: i64 = conn.query_row(
        "SELECT COUNT(*)
         FROM git_item_map m
         JOIN items i ON i.id = m.item_id
         WHERE i.project_id = ?1 AND m.conflict_state = 'pending'",
        [project_id],
        |r| r.get(0),
    )?;
    Ok(n.max(0) as usize)
}
