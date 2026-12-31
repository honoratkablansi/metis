//! Remote Git TODO sync (`doc/GIT-SYNC.md`).
//!
//! Architecture:
//! - Multiple global remote Git TODO sources (`git_sources`).
//! - Many-to-many project links (`project_git_links`): a project can pull from
//!   multiple Git TODO repos, and can push to **at most one** (enforced by
//!   `idx_project_git_one_push`).
//! - Supports manual sync, periodic intervals, and **daily at 00:00 (default)**
//!   with missed-window catch-up.
//! - Pull-before-push 3-way merge with a span-preserving Markdown line patcher
//!   for clean 1-line Git diffs.

pub mod cli;
pub mod db;
pub mod markdown;
pub mod native_git;
pub mod schedule;
pub mod transport;

use std::collections::{BTreeMap, HashMap, HashSet};

use anyhow::{Result, bail};
use chrono::NaiveDateTime;

use crate::git_sync::db::{
    ConflictPolicy, GitItemMap, GitSource, ProjectGitLink, PullMode, RemoteDeletePolicy,
    SectionMode,
};
use crate::git_sync::markdown::{PatchOp, ParsedDoc, ParsedTask, TaskState, format_line_diff};
use crate::git_sync::schedule::SyncSchedule;
use crate::git_sync::transport::{
    FetchResult, ForgeHttpTransport, GitTransport, PushOutcome, PushRequest,
};
use crate::store::{Id, NewItem, Store, now_string};

const IN_PROGRESS_LABEL: &str = "in-progress";
const REMOVED_UPSTREAM_LABEL: &str = "removed-in-git";
const REMOVED_SECTION_NAME: &str = "Removed in Git";
const MAX_PUSH_RETRIES: usize = 3;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PullReport {
    pub source_name: String,
    pub rel_path: String,
    pub not_modified: bool,
    pub added: usize,
    pub updated: usize,
    pub removed_upstream: usize,
    pub dry_run: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PushReport {
    pub source_name: String,
    pub rel_path: String,
    pub nothing_to_push: bool,
    pub updated: usize,
    pub added: usize,
    pub deleted: usize,
    pub conflicts: usize,
    pub commit_message: String,
    pub commit_sha: Option<String>,
    pub diff_preview: String,
    pub dry_run: bool,
}

#[derive(Clone, Debug, Default)]
pub struct SyncReport {
    pub pulls: Vec<PullReport>,
    pub push: Option<PushReport>,
}

/// Build the appropriate [`GitTransport`] for `source`, automatically picking
/// [`native_git::NativeGitTransport`] for SSH / `file://` / Duskforge remotes
/// and [`ForgeHttpTransport`] for GitHub / GitLab / Forgejo / Raw HTTPS.
pub fn transport_for_source(source: &GitSource) -> Result<Box<dyn GitTransport>> {
    let secret = match source.keyring_ref.as_deref() {
        Some(acc) => transport::load_token(acc)?,
        None => None,
    };
    let resolved = transport::resolve_provider(&source.repo_url, source.provider)?;
    match resolved {
        transport::ResolvedProvider::NativeGit {
            remote_url,
            is_duskforge,
        } => Ok(Box::new(native_git::NativeGitTransport::new(
            source.id,
            remote_url,
            source.branch.clone(),
            secret,
            is_duskforge,
        ))),
        other => Ok(Box::new(ForgeHttpTransport::new(
            other,
            source.branch.clone(),
            secret,
        ))),
    }
}

/// Compute the Metis section name for a parsed remote section under `link`,
/// applying `section_mode` (`Auto` prefixes when the project has ≥2 links).
fn target_section_name(
    source_name: &str,
    remote_section: Option<&str>,
    mode: SectionMode,
    project_link_count: usize,
) -> Option<String> {
    let effective = match mode {
        SectionMode::Auto => {
            if project_link_count >= 2 {
                SectionMode::Prefix
            } else {
                SectionMode::Merge
            }
        }
        other => other,
    };
    match effective {
        SectionMode::SingleSection => Some(source_name.to_string()),
        SectionMode::Prefix => match remote_section {
            Some(sec) => Some(format!("{source_name} · {sec}")),
            None => Some(source_name.to_string()),
        },
        SectionMode::Merge | SectionMode::Auto => remote_section.map(str::to_string),
    }
}

/// Inverse of `target_section_name` when pushing a brand-new local task back to
/// its push target repo.
fn remote_section_from_local(
    source_name: &str,
    local_section: Option<&str>,
    mode: SectionMode,
    project_link_count: usize,
) -> Option<String> {
    let local = local_section?;
    if local == REMOVED_SECTION_NAME {
        return None;
    }
    let effective = match mode {
        SectionMode::Auto => {
            if project_link_count >= 2 {
                SectionMode::Prefix
            } else {
                SectionMode::Merge
            }
        }
        other => other,
    };
    match effective {
        SectionMode::SingleSection => None,
        SectionMode::Prefix => {
            let prefix = format!("{source_name} · ");
            if let Some(stripped) = local.strip_prefix(&prefix) {
                Some(stripped.to_string())
            } else if local == source_name {
                None
            } else {
                Some(local.to_string())
            }
        }
        SectionMode::Merge | SectionMode::Auto => Some(local.to_string()),
    }
}

fn ensure_section_id(store: &mut Store, project_id: Id, name: &str) -> Result<Id> {
    if let Some(sec) = store
        .sections
        .iter()
        .find(|s| s.project_id == project_id && s.name == name)
    {
        return Ok(sec.id);
    }
    store.add_section(project_id, name)
}

fn ensure_label_id(store: &mut Store, name: &str) -> Result<Id> {
    if let Some(l) = store
        .labels
        .iter()
        .find(|l| l.name.eq_ignore_ascii_case(name))
    {
        return Ok(l.id);
    }
    store.add_label(name)
}

fn has_label_named(store: &Store, item_id: Id, name: &str) -> bool {
    let Some(item) = store.item(item_id) else {
        return false;
    };
    item.labels.iter().any(|&lid| {
        store
            .label(lid)
            .is_some_and(|l| l.name.eq_ignore_ascii_case(name))
    })
}

fn set_item_label(store: &mut Store, item_id: Id, label_name: &str, present: bool) -> Result<()> {
    let Some(mut item) = store.item(item_id).cloned() else {
        return Ok(());
    };
    if present {
        let lid = ensure_label_id(store, label_name)?;
        if !item.labels.contains(&lid) {
            item.labels.push(lid);
            store.update_item(&item)?;
        }
    } else if let Some(lid) = store
        .labels
        .iter()
        .find(|l| l.name.eq_ignore_ascii_case(label_name))
        .map(|l| l.id)
        && let Some(pos) = item.labels.iter().position(|&id| id == lid)
    {
        item.labels.remove(pos);
        store.update_item(&item)?;
    }
    Ok(())
}

/// Match parsed remote tasks against existing `git_item_map` rows for a file.
/// Returns `remote_idx -> existing GitItemMap`.
fn match_remote_to_maps<'a>(
    remote_tasks: &[ParsedTask],
    maps: &'a [GitItemMap],
) -> HashMap<usize, &'a GitItemMap> {
    let mut matched = HashMap::new();
    let mut used_items: HashSet<Id> = HashSet::new();

    // Pass 1: exact `task_key` match (covers explicit anchors & unchanged section+title).
    let by_key: HashMap<&str, Vec<&GitItemMap>> = {
        let mut m: HashMap<&str, Vec<&GitItemMap>> = HashMap::new();
        for row in maps {
            m.entry(row.task_key.as_str()).or_default().push(row);
        }
        m
    };
    for (idx, rt) in remote_tasks.iter().enumerate() {
        if let Some(cands) = by_key.get(rt.task_key.as_str())
            && let Some(row) = cands.iter().find(|r| !used_items.contains(&r.item_id))
        {
            used_items.insert(row.item_id);
            matched.insert(idx, *row);
        }
    }

    // Pass 2: same line index inside the same section (catches remote renames in place).
    for (idx, rt) in remote_tasks.iter().enumerate() {
        if matched.contains_key(&idx) {
            continue;
        }
        if let Some(row) = maps.iter().find(|r| {
            !used_items.contains(&r.item_id)
                && r.base_line == Some(rt.line_idx)
                && r.base_section == rt.section
        }) {
            used_items.insert(row.item_id);
            matched.insert(idx, row);
        }
    }

    matched
}

/// Pull a single project-to-git link using `transport`.
///
/// Supports both single-file paths (`TODO.md`) and monorepo globs (`*/TODO.md`,
/// `projects/**/ROADMAP.md`): when a glob matches multiple files, every matched
/// file is pulled and its sections are namespaced by its relative folder/stem.
pub fn pull_link(
    store: &mut Store,
    source: &GitSource,
    link: &ProjectGitLink,
    transport: &dyn GitTransport,
    dry_run: bool,
) -> Result<PullReport> {
    let pattern = source.path_glob.trim();
    let files = transport.list_matching_files(pattern)?;
    if files.is_empty() {
        return Ok(PullReport {
            source_name: source.name.clone(),
            rel_path: pattern.to_string(),
            not_modified: true,
            dry_run,
            ..Default::default()
        });
    }
    let multi_file = files.len() > 1;
    let mut aggregate = PullReport {
        source_name: source.name.clone(),
        rel_path: pattern.to_string(),
        not_modified: true,
        dry_run,
        ..Default::default()
    };
    for rel_path in files {
        let rep = pull_single_file(store, source, link, transport, &rel_path, multi_file, dry_run)?;
        if !rep.not_modified {
            aggregate.not_modified = false;
        }
        aggregate.added += rep.added;
        aggregate.updated += rep.updated;
        aggregate.removed_upstream += rep.removed_upstream;
    }
    Ok(aggregate)
}

fn file_display_prefix(source_name: &str, rel_path: &str, multi_file: bool) -> String {
    if !multi_file {
        return source_name.to_string();
    }
    let trimmed = rel_path.trim_start_matches('/');
    if let Some((dir, _)) = trimmed.rsplit_once('/') {
        let leaf = dir.rsplit('/').next().unwrap_or(dir);
        if !leaf.is_empty() {
            return format!("{source_name}/{leaf}");
        }
    }
    format!("{source_name}/{trimmed}")
}

fn pull_single_file(
    store: &mut Store,
    source: &GitSource,
    link: &ProjectGitLink,
    transport: &dyn GitTransport,
    rel_path: &str,
    multi_file: bool,
    dry_run: bool,
) -> Result<PullReport> {
    let rel_path = rel_path.to_string();
    let project_link_count = db::links_for_project(&store.conn, link.project_id)?.len();
    let effective_link_count = if multi_file {
        project_link_count.max(2)
    } else {
        project_link_count
    };
    let section_prefix = file_display_prefix(&source.name, &rel_path, multi_file);
    let file_row = db::get_or_create_file(&store.conn, link.id, &rel_path)?;

    let fetch = transport.fetch_file(
        &rel_path,
        file_row.etag.as_deref(),
        file_row.base_blob_sha.as_deref(),
    )?;

    let (remote_ref, remote_content) = match fetch {
        FetchResult::NotModified => {
            if !dry_run {
                let ts = now_string();
                db::record_source_sync(&store.conn, source.id, Some(&ts), None)?;
            }
            return Ok(PullReport {
                source_name: source.name.clone(),
                rel_path,
                not_modified: true,
                dry_run,
                ..Default::default()
            });
        }
        FetchResult::Updated { file, content } => (file, content),
    };

    let doc = markdown::parse(&remote_content);
    let existing_maps = db::item_maps_for_file(&store.conn, file_row.id)?;
    let matched = match_remote_to_maps(&doc.tasks, &existing_maps);
    let matched_item_ids: HashSet<Id> = matched.values().map(|m| m.item_id).collect();

    let mut report = PullReport {
        source_name: source.name.clone(),
        rel_path: rel_path.clone(),
        not_modified: false,
        dry_run,
        ..Default::default()
    };

    let tag_with_source = matches!(link.section_mode, SectionMode::Merge) && project_link_count >= 2;

    // Track newly created/matched Metis item IDs by parsed task index so subtasks
    // attach to their parent item cleanly.
    let mut task_idx_to_item_id: HashMap<usize, Id> = HashMap::new();

    for (idx, rt) in doc.tasks.iter().enumerate() {
        let target_sec_name = target_section_name(
            &section_prefix,
            rt.section.as_deref(),
            link.section_mode,
            effective_link_count,
        );

        if let Some(existing_map) = matched.get(&idx) {
            task_idx_to_item_id.insert(idx, existing_map.item_id);
            let Some(current_item) = store.item(existing_map.item_id).cloned() else {
                continue;
            };
            let current_in_prog = has_label_named(store, current_item.id, IN_PROGRESS_LABEL);
            let remote_checked = rt.state.is_checked();
            let remote_in_prog = rt.state.is_in_progress();

            let changed = match link.pull_mode {
                PullMode::Mirror => {
                    current_item.content != rt.title
                        || current_item.checked != remote_checked
                        || current_in_prog != remote_in_prog
                        || existing_map.base_section != rt.section
                }
                PullMode::Append => {
                    // Append-only: never overwrite local title; only propagate remote completions.
                    !current_item.checked && remote_checked
                }
            };

            if changed {
                report.updated += 1;
                if !dry_run {
                    match link.pull_mode {
                        PullMode::Mirror => {
                            let target_sec_id = match target_sec_name.as_deref() {
                                Some(name) => Some(ensure_section_id(store, link.project_id, name)?),
                                None => None,
                            };
                            let mut updated = current_item.clone();
                            updated.content = rt.title.clone();
                            if !rt.description.is_empty() && updated.description.is_empty() {
                                updated.description = rt.description.clone();
                            }
                            if existing_map.base_section != rt.section {
                                updated.section_id = target_sec_id;
                            }
                            store.update_item(&updated)?;
                            if current_item.checked != remote_checked {
                                store.set_checked(updated.id, remote_checked)?;
                            }
                            if current_in_prog != remote_in_prog {
                                set_item_label(store, updated.id, IN_PROGRESS_LABEL, remote_in_prog)?;
                            }
                        }
                        PullMode::Append => {
                            store.set_checked(current_item.id, true)?;
                        }
                    }
                }
            }

            if !dry_run {
                db::upsert_item_map(
                    &store.conn,
                    &GitItemMap {
                        item_id: existing_map.item_id,
                        file_id: file_row.id,
                        task_key: rt.task_key.clone(),
                        base_line: Some(rt.line_idx),
                        base_title: rt.title.clone(),
                        base_checked: remote_checked,
                        base_in_prog: remote_in_prog,
                        base_section: rt.section.clone(),
                        conflict_state: None,
                        remote_title: None,
                        remote_checked: None,
                    },
                )?;
            }
        } else {
            report.added += 1;
            if !dry_run {
                let target_sec_id = match target_sec_name.as_deref() {
                    Some(name) => Some(ensure_section_id(store, link.project_id, name)?),
                    None => None,
                };
                let parent_id = rt
                    .parent_idx
                    .and_then(|pidx| task_idx_to_item_id.get(&pidx).copied());

                let mut label_ids: Vec<Id> = Vec::new();
                if rt.state.is_in_progress() {
                    label_ids.push(ensure_label_id(store, IN_PROGRESS_LABEL)?);
                }
                if tag_with_source {
                    label_ids.push(ensure_label_id(store, &source.name)?);
                }

                let item_id = store.add_item(NewItem {
                    project_id: link.project_id,
                    section_id: target_sec_id,
                    parent_id,
                    content: &rt.title,
                    priority: 4,
                    due: None,
                    due_time: None,
                    labels: &label_ids,
                    at_start: false,
                })?;
                if !rt.description.is_empty()
                    && let Some(mut item) = store.item(item_id).cloned()
                {
                    item.description = rt.description.clone();
                    store.update_item(&item)?;
                }
                if rt.state.is_checked() {
                    store.set_checked(item_id, true)?;
                }
                let source_ref = format!("git:{}:{}:{}", source.id, rel_path, rt.task_key);
                store.conn.execute(
                    "UPDATE items SET source_ref=?2 WHERE id=?1",
                    rusqlite::params![item_id, source_ref],
                )?;

                db::upsert_item_map(
                    &store.conn,
                    &GitItemMap {
                        item_id,
                        file_id: file_row.id,
                        task_key: rt.task_key.clone(),
                        base_line: Some(rt.line_idx),
                        base_title: rt.title.clone(),
                        base_checked: rt.state.is_checked(),
                        base_in_prog: rt.state.is_in_progress(),
                        base_section: rt.section.clone(),
                        conflict_state: None,
                        remote_title: None,
                        remote_checked: None,
                    },
                )?;
                task_idx_to_item_id.insert(idx, item_id);
            }
        }
    }

    // Handle items that were previously synced from this file but disappeared upstream.
    for old_map in &existing_maps {
        if matched_item_ids.contains(&old_map.item_id) {
            continue;
        }
        let Some(item) = store.item(old_map.item_id).cloned() else {
            if !dry_run {
                db::delete_item_map(&store.conn, old_map.item_id)?;
            }
            continue;
        };
        report.removed_upstream += 1;
        if !dry_run {
            let has_notarization = store
                .notarizations
                .iter()
                .any(|n| n.item_id == Some(item.id));
            match source.remote_delete_policy {
                RemoteDeletePolicy::Delete if !has_notarization => {
                    store.delete_item(item.id)?;
                }
                RemoteDeletePolicy::Complete => {
                    store.set_checked(item.id, true)?;
                    db::delete_item_map(&store.conn, item.id)?;
                }
                RemoteDeletePolicy::ArchiveSection | RemoteDeletePolicy::Delete => {
                    let sec_id = ensure_section_id(store, link.project_id, REMOVED_SECTION_NAME)?;
                    let mut moved = item.clone();
                    moved.section_id = Some(sec_id);
                    store.update_item(&moved)?;
                    set_item_label(store, item.id, REMOVED_UPSTREAM_LABEL, true)?;
                    db::delete_item_map(&store.conn, item.id)?;
                }
            }
        }
    }

    if !dry_run {
        let ts = now_string();
        db::update_file_after_pull(
            &store.conn,
            file_row.id,
            &remote_ref.blob_sha,
            &remote_ref.commit_sha,
            remote_ref.etag.as_deref(),
            &remote_content,
            &ts,
        )?;
        db::record_source_sync(&store.conn, source.id, Some(&ts), None)?;
    }

    Ok(report)
}

/// Push local changes in `project_id` to its single designated push target
/// (`can_push = 1`), using pull-before-push + 3-way merge + minimal surgical diff.
///
/// Tasks pulled from OTHER (pull-only) sources linked to the same project are
/// never pushed or duplicated into the push target.
pub fn push_project(
    store: &mut Store,
    project_id: Id,
    transport: &dyn GitTransport,
    custom_message: Option<&str>,
    dry_run: bool,
) -> Result<PushReport> {
    let Some(link) = db::push_link_for_project(&store.conn, project_id)? else {
        bail!(
            "project {project_id} has no push target configured (use `metis git link <project> <source> --push`)"
        );
    };
    let Some(source) = db::get_source(&store.conn, link.source_id)? else {
        bail!("git source {} not found", link.source_id);
    };
    push_link(store, &source, &link, transport, custom_message, dry_run)
}

/// Push local changes for a specific `can_push = 1` link.
pub fn push_link(
    store: &mut Store,
    source: &GitSource,
    link: &ProjectGitLink,
    transport: &dyn GitTransport,
    custom_message: Option<&str>,
    dry_run: bool,
) -> Result<PushReport> {
    if !link.can_push {
        bail!(
            "git source “{}” is linked pull-only on project {}",
            source.name,
            link.project_id
        );
    }

    let rel_path = source.path_glob.trim().to_string();
    let project_link_count = db::links_for_project(&store.conn, link.project_id)?.len();
    let file_row = db::get_or_create_file(&store.conn, link.id, &rel_path)?;

    for attempt in 0..MAX_PUSH_RETRIES {
        // 1. Always fetch latest remote file before pushing (pull-before-push).
        let fetch = transport.fetch_file(&rel_path, None, None)?;
        let (remote_ref, remote_content) = match fetch {
            FetchResult::Updated { file, content } => (file, content),
            FetchResult::NotModified => {
                // `known_sha = None` shouldn't return NotModified, but handle gracefully.
                let content = file_row.base_content.clone().unwrap_or_default();
                let sha = file_row.base_blob_sha.clone().unwrap_or_default();
                (
                    transport::RemoteFileRef {
                        rel_path: rel_path.clone(),
                        blob_sha: sha.clone(),
                        commit_sha: sha,
                        etag: None,
                    },
                    content,
                )
            }
        };

        let remote_doc = markdown::parse(&remote_content);
        let existing_maps = db::item_maps_for_file(&store.conn, file_row.id)?;
        let matched = match_remote_to_maps(&remote_doc.tasks, &existing_maps);
        let item_to_remote: HashMap<Id, &ParsedTask> = matched
            .iter()
            .map(|(&idx, m)| (m.item_id, &remote_doc.tasks[idx]))
            .collect();

        // All items in this project that belong to ANY git link (so we don't push
        // items pulled from other read-only pull sources!).
        let all_project_mapped: HashMap<Id, Id> =
            db::mapped_item_ids_for_project(&store.conn, link.project_id)?
                .into_iter()
                .collect();

        let mut ops: Vec<PatchOp> = Vec::new();
        let mut updated_count = 0usize;
        let mut added_count = 0usize;
        let mut deleted_count = 0usize;
        let mut conflicts = 0usize;
        let mut single_change_desc: Option<String> = None;

        // Track remote-only changes we should apply locally after merge.
        let mut remote_only_updates: Vec<(Id, &ParsedTask)> = Vec::new();
        let mut pending_conflicts: Vec<(GitItemMap, String, bool)> = Vec::new();

        // 2. 3-way compare every item previously mapped to THIS push file.
        for map in &existing_maps {
            let local_opt = store.item(map.item_id).cloned();
            let remote_opt = item_to_remote.get(&map.item_id).copied();

            match (local_opt, remote_opt) {
                (None, Some(rt)) => {
                    // Deleted locally in Metis -> delete line in remote file.
                    ops.push(PatchOp::DeleteLine {
                        line_idx: rt.line_idx,
                    });
                    deleted_count += 1;
                    single_change_desc = Some(format!("remove \"{}\"", rt.title));
                }
                (None, None) => {
                    // Deleted on both sides; clean up map later.
                }
                (Some(local), Some(rt)) => {
                    let local_in_prog = has_label_named(store, local.id, IN_PROGRESS_LABEL);
                    let local_state = TaskState::from_flags(local.checked, local_in_prog);
                    let base_state = TaskState::from_flags(map.base_checked, map.base_in_prog);

                    let local_state_changed = local_state != base_state;
                    let remote_state_changed = rt.state != base_state;
                    let local_title_changed = local.content != map.base_title;
                    let remote_title_changed = rt.title != map.base_title;

                    let state_conflict =
                        local_state_changed && remote_state_changed && local_state != rt.state;
                    let title_conflict =
                        local_title_changed && remote_title_changed && local.content != rt.title;

                    if state_conflict || title_conflict {
                        match source.conflict_policy {
                            ConflictPolicy::Ask => {
                                conflicts += 1;
                                pending_conflicts.push((
                                    map.clone(),
                                    rt.title.clone(),
                                    rt.state.is_checked(),
                                ));
                                continue;
                            }
                            ConflictPolicy::RemoteWins => {
                                remote_only_updates.push((local.id, rt));
                                continue;
                            }
                            ConflictPolicy::LocalWins => {
                                // Fall through and push local values.
                            }
                        }
                    }

                    // Apply remote-only changes locally if local didn't change that field.
                    if (!local_state_changed && remote_state_changed)
                        || (!local_title_changed && remote_title_changed)
                    {
                        remote_only_updates.push((local.id, rt));
                    }

                    // Patch local changes onto remote file.
                    let mut touched = false;
                    if local_state_changed && local_state != rt.state {
                        ops.push(PatchOp::SetState {
                            line_idx: rt.line_idx,
                            state: local_state,
                        });
                        touched = true;
                        single_change_desc = Some(match local_state {
                            TaskState::Done => format!("check off \"{}\"", local.content),
                            TaskState::Open => format!("reopen \"{}\"", local.content),
                            TaskState::InProgress => format!("mark in progress \"{}\"", local.content),
                        });
                    }
                    if local_title_changed && local.content != rt.title {
                        ops.push(PatchOp::SetTitle {
                            line_idx: rt.line_idx,
                            new_title: local.content.clone(),
                        });
                        touched = true;
                        single_change_desc = Some(format!("rename \"{}\"", local.content));
                    }
                    if touched {
                        updated_count += 1;
                    }
                }
                (Some(_local), None) => {
                    // Remote deleted it; let pull handle remote deletion policy.
                }
            }
        }

        if conflicts > 0 {
            if !dry_run {
                for (mut map, r_title, r_checked) in pending_conflicts {
                    map.conflict_state = Some("pending".into());
                    map.remote_title = Some(r_title);
                    map.remote_checked = Some(r_checked);
                    db::upsert_item_map(&store.conn, &map)?;
                }
            }
            return Ok(PushReport {
                source_name: source.name.clone(),
                rel_path,
                conflicts,
                dry_run,
                ..Default::default()
            });
        }

        // 3. Brand-new items created directly in Metis inside this project
        //    (items NOT mapped to any git source yet) -> push to this project's push target!
        let new_local_items: Vec<crate::store::Item> = store
            .items
            .iter()
            .filter(|i| {
                i.project_id == link.project_id
                    && !all_project_mapped.contains_key(&i.id)
                    && i.section_id
                        .and_then(|sid| store.section(sid))
                        .is_none_or(|s| s.name != REMOVED_SECTION_NAME)
            })
            .cloned()
            .collect();

        // Insert roots first, then subtasks under their parent.
        let mut new_roots = Vec::new();
        let mut new_subs = Vec::new();
        for item in new_local_items {
            if item.parent_id.is_none() {
                new_roots.push(item);
            } else {
                new_subs.push(item);
            }
        }
        let mut newly_pushed_items: Vec<(Id, Option<String>)> = Vec::new();

        for item in new_roots {
            let local_sec = item
                .section_id
                .and_then(|sid| store.section(sid))
                .map(|s| s.name.as_str());
            let rem_sec = remote_section_from_local(
                &source.name,
                local_sec,
                link.section_mode,
                project_link_count,
            );
            let state = TaskState::from_flags(
                item.checked,
                has_label_named(store, item.id, IN_PROGRESS_LABEL),
            );
            let anchor = source.use_anchors.then(|| format!("i{}", item.id));
            ops.push(PatchOp::InsertTask {
                section: rem_sec.clone(),
                state,
                title: item.content.clone(),
                indent: 0,
                after_line: None,
                anchor,
            });
            newly_pushed_items.push((item.id, rem_sec));
            added_count += 1;
            single_change_desc = Some(format!("add \"{}\"", item.content));
        }
        for item in new_subs {
            let parent_line = item
                .parent_id
                .and_then(|pid| item_to_remote.get(&pid))
                .map(|rt| rt.line_idx);
            let local_sec = item
                .section_id
                .and_then(|sid| store.section(sid))
                .map(|s| s.name.as_str());
            let rem_sec = remote_section_from_local(
                &source.name,
                local_sec,
                link.section_mode,
                project_link_count,
            );
            let state = TaskState::from_flags(
                item.checked,
                has_label_named(store, item.id, IN_PROGRESS_LABEL),
            );
            let anchor = source.use_anchors.then(|| format!("i{}", item.id));
            ops.push(PatchOp::InsertTask {
                section: rem_sec.clone(),
                state,
                title: item.content.clone(),
                indent: if parent_line.is_some() { 2 } else { 0 },
                after_line: parent_line,
                anchor,
            });
            newly_pushed_items.push((item.id, rem_sec));
            added_count += 1;
            single_change_desc = Some(format!("add \"{}\"", item.content));
        }

        if ops.is_empty() {
            return Ok(PushReport {
                source_name: source.name.clone(),
                rel_path,
                nothing_to_push: true,
                dry_run,
                ..Default::default()
            });
        }

        let new_content = markdown::apply_patches(&remote_content, &ops);
        let diff_preview = format_line_diff(&remote_content, &new_content);
        let total_changes = updated_count + added_count + deleted_count;
        let summary = if total_changes == 1 {
            single_change_desc.unwrap_or_else(|| "update 1 task".into())
        } else {
            let mut parts = Vec::new();
            if updated_count > 0 {
                parts.push(format!("update {updated_count}"));
            }
            if added_count > 0 {
                parts.push(format!("add {added_count}"));
            }
            if deleted_count > 0 {
                parts.push(format!("remove {deleted_count}"));
            }
            format!("{} tasks", parts.join(", "))
        };
        let commit_message = match custom_message {
            Some(m) if !m.trim().is_empty() => m.trim().to_string(),
            _ => source.commit_template.replace("{summary}", &summary),
        };

        if dry_run {
            return Ok(PushReport {
                source_name: source.name.clone(),
                rel_path,
                updated: updated_count,
                added: added_count,
                deleted: deleted_count,
                commit_message,
                diff_preview,
                dry_run: true,
                ..Default::default()
            });
        }

        let push_req = PushRequest {
            rel_path: rel_path.clone(),
            expected_blob_sha: remote_ref.blob_sha.clone(),
            new_content: new_content.clone(),
            commit_message: commit_message.clone(),
            author_name: source.commit_author_name.clone(),
            author_email: source.commit_author_email.clone(),
            target_branch: source.effective_push_branch().to_string(),
        };

        match transport.push_file(&push_req)? {
            PushOutcome::Conflict => {
                if attempt + 1 >= MAX_PUSH_RETRIES {
                    bail!(
                        "remote file {} changed concurrently {MAX_PUSH_RETRIES} times; retry push shortly",
                        rel_path
                    );
                }
                continue;
            }
            PushOutcome::Pushed {
                new_blob_sha,
                new_commit_sha,
            } => {
                // Apply any non-conflicting remote-only updates into SQLite.
                for (item_id, rt) in remote_only_updates {
                    if let Some(mut item) = store.item(item_id).cloned() {
                        if item.content != rt.title {
                            item.content = rt.title.clone();
                            store.update_item(&item)?;
                        }
                        if item.checked != rt.state.is_checked() {
                            store.set_checked(item_id, rt.state.is_checked())?;
                        }
                        set_item_label(
                            store,
                            item_id,
                            IN_PROGRESS_LABEL,
                            rt.state.is_in_progress(),
                        )?;
                    }
                }

                // Refresh base snapshot & item maps from the exact pushed content.
                let pushed_doc = markdown::parse(&new_content);
                refresh_maps_after_push(
                    store,
                    source.id,
                    file_row.id,
                    &rel_path,
                    &pushed_doc,
                    &existing_maps,
                    &newly_pushed_items,
                )?;

                let ts = now_string();
                db::update_file_after_push(
                    &store.conn,
                    file_row.id,
                    &new_blob_sha,
                    &new_commit_sha,
                    &new_content,
                    &ts,
                )?;
                db::record_source_sync(&store.conn, source.id, Some(&ts), None)?;

                return Ok(PushReport {
                    source_name: source.name.clone(),
                    rel_path,
                    updated: updated_count,
                    added: added_count,
                    deleted: deleted_count,
                    commit_message,
                    commit_sha: Some(new_commit_sha),
                    diff_preview,
                    dry_run: false,
                    ..Default::default()
                });
            }
        }
    }

    unreachable!()
}

fn refresh_maps_after_push(
    store: &mut Store,
    source_id: Id,
    file_id: Id,
    rel_path: &str,
    pushed_doc: &ParsedDoc,
    existing_maps: &[GitItemMap],
    newly_pushed: &[(Id, Option<String>)],
) -> Result<()> {
    // Re-index pushed tasks by (section, title) -> list of tasks.
    let mut by_sec_title: BTreeMap<(Option<String>, String), Vec<&ParsedTask>> = BTreeMap::new();
    for pt in &pushed_doc.tasks {
        by_sec_title
            .entry((pt.section.clone(), pt.title.clone()))
            .or_default()
            .push(pt);
    }

    let mut used_lines: HashSet<usize> = HashSet::new();

    // Update existing mapped items that still exist locally.
    for old in existing_maps {
        let Some(local) = store.item(old.item_id).cloned() else {
            db::delete_item_map(&store.conn, old.item_id)?;
            continue;
        };
        let local_in_prog = has_label_named(store, local.id, IN_PROGRESS_LABEL);
        let matched_pt = by_sec_title
            .get(&(old.base_section.clone(), local.content.clone()))
            .and_then(|v| v.iter().copied().find(|pt| !used_lines.contains(&pt.line_idx)))
            .or_else(|| {
                pushed_doc
                    .tasks
                    .iter()
                    .find(|pt| !used_lines.contains(&pt.line_idx) && pt.title == local.content)
            });

        if let Some(pt) = matched_pt {
            used_lines.insert(pt.line_idx);
            db::upsert_item_map(
                &store.conn,
                &GitItemMap {
                    item_id: local.id,
                    file_id,
                    task_key: pt.task_key.clone(),
                    base_line: Some(pt.line_idx),
                    base_title: pt.title.clone(),
                    base_checked: local.checked,
                    base_in_prog: local_in_prog,
                    base_section: pt.section.clone(),
                    conflict_state: None,
                    remote_title: None,
                    remote_checked: None,
                },
            )?;
        }
    }

    // Record provenance for newly pushed Metis tasks.
    for (item_id, rem_sec) in newly_pushed {
        let Some(local) = store.item(*item_id).cloned() else {
            continue;
        };
        let local_in_prog = has_label_named(store, local.id, IN_PROGRESS_LABEL);
        let matched_pt = by_sec_title
            .get(&(rem_sec.clone(), local.content.clone()))
            .and_then(|v| v.iter().copied().find(|pt| !used_lines.contains(&pt.line_idx)))
            .or_else(|| {
                pushed_doc
                    .tasks
                    .iter()
                    .find(|pt| !used_lines.contains(&pt.line_idx) && pt.title == local.content)
            });
        if let Some(pt) = matched_pt {
            used_lines.insert(pt.line_idx);
            let source_ref = format!("git:{source_id}:{rel_path}:{}", pt.task_key);
            store.conn.execute(
                "UPDATE items SET source_ref=?2 WHERE id=?1",
                rusqlite::params![local.id, source_ref],
            )?;
            db::upsert_item_map(
                &store.conn,
                &GitItemMap {
                    item_id: local.id,
                    file_id,
                    task_key: pt.task_key.clone(),
                    base_line: Some(pt.line_idx),
                    base_title: pt.title.clone(),
                    base_checked: local.checked,
                    base_in_prog: local_in_prog,
                    base_section: pt.section.clone(),
                    conflict_state: None,
                    remote_title: None,
                    remote_checked: None,
                },
            )?;
        }
    }
    Ok(())
}

/// Sync all enabled pull links and the single push target (if any) on `project_id`.
pub fn sync_project_with(
    store: &mut Store,
    project_id: Id,
    dry_run: bool,
    mut make_transport: impl FnMut(&GitSource) -> Result<Box<dyn GitTransport>>,
) -> Result<SyncReport> {
    let links = db::links_for_project(&store.conn, project_id)?;
    let mut out = SyncReport::default();

    // 1. Pull every enabled link (N pull sources supported).
    for link in &links {
        if !link.enabled {
            continue;
        }
        let Some(src) = db::get_source(&store.conn, link.source_id)? else {
            continue;
        };
        if !src.enabled {
            continue;
        }
        let tr = make_transport(&src)?;
        out.pulls.push(pull_link(store, &src, link, tr.as_ref(), dry_run)?);
    }

    // 2. Push to the project's single push target (at most 1).
    if let Some(push_l) = links.iter().find(|l| l.can_push && l.enabled)
        && let Some(src) = db::get_source(&store.conn, push_l.source_id)?
        && src.enabled
    {
        let tr = make_transport(&src)?;
        out.push = Some(push_link(store, &src, push_l, tr.as_ref(), None, dry_run)?);
    }

    Ok(out)
}

/// Resolve a pending 3-way merge conflict on `item_id`.
///
/// - `keep_mine = true`: keeps the local title & completion state and advances
///   `git_item_map` base fields to match the remote's version so the next push
///   overwrites remote cleanly with the local values.
/// - `keep_mine = false`: adopts `remote_title` and `remote_checked` into the
///   local Metis task and clears the conflict flag.
pub fn resolve_item_conflict(store: &mut Store, item_id: Id, keep_mine: bool) -> Result<()> {
    let Some(prov) = db::item_provenance(&store.conn, item_id)? else {
        bail!("task {item_id} is not linked to a git source");
    };
    let mut map = prov.map;
    if map.conflict_state.as_deref() != Some("pending") {
        return Ok(());
    }
    let remote_title = map
        .remote_title
        .clone()
        .unwrap_or_else(|| map.base_title.clone());
    let remote_checked = map.remote_checked.unwrap_or(map.base_checked);

    if !keep_mine
        && let Some(mut item) = store.item(item_id).cloned()
    {
        if item.content != remote_title {
            item.content = remote_title.clone();
            store.update_item(&item)?;
        }
        if item.checked != remote_checked {
            store.set_checked(item_id, remote_checked)?;
        }
    }
    // Advance base to what remote currently holds so if `keep_mine` is true,
    // local now differs cleanly from base and will push on next sync; if
    // `keep_mine` is false, local == base == remote.
    map.base_title = remote_title;
    map.base_checked = remote_checked;
    map.conflict_state = None;
    map.remote_title = None;
    map.remote_checked = None;
    db::upsert_item_map(&store.conn, &map)?;
    Ok(())
}

/// Return all enabled sources whose resolved schedule is due at `now`.
pub fn due_sources(
    store: &Store,
    global_default: SyncSchedule,
    now: NaiveDateTime,
) -> Result<Vec<GitSource>> {
    let sources = db::list_sources(&store.conn)?;
    let mut due = Vec::new();
    for src in sources {
        if !src.enabled {
            continue;
        }
        let sched = schedule::resolve(&src, global_default);
        let last = src
            .last_synced_at
            .as_deref()
            .and_then(schedule::parse_timestamp);
        if schedule::is_due(sched, last, now) {
            due.push(src);
        }
    }
    Ok(due)
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD as BASE64;
    use chrono::NaiveDate;
    use serde_json::json;

    use super::*;
    use crate::git_sync::db::{NewGitSource, Provider, ScheduleKind};
    use crate::store::tests::store;

    /// In-memory fake remote Git server for deterministic sync tests.
    #[derive(Clone)]
    struct MemoryRemote {
        state: Arc<Mutex<(String, String, u64)>>, // (content, blob_sha, version)
    }

    impl MemoryRemote {
        fn new(initial: &str) -> Self {
            Self {
                state: Arc::new(Mutex::new((initial.to_string(), "sha-1".to_string(), 1))),
            }
        }

        fn content(&self) -> String {
            self.state.lock().unwrap().0.clone()
        }

        fn overwrite(&self, next: &str) {
            let mut g = self.state.lock().unwrap();
            g.2 += 1;
            g.0 = next.to_string();
            g.1 = format!("sha-{}", g.2);
        }
    }

    impl GitTransport for MemoryRemote {
        fn fetch_file(
            &self,
            rel_path: &str,
            _etag: Option<&str>,
            known_sha: Option<&str>,
        ) -> Result<FetchResult> {
            let g = self.state.lock().unwrap();
            if known_sha == Some(g.1.as_str()) {
                return Ok(FetchResult::NotModified);
            }
            Ok(FetchResult::Updated {
                file: transport::RemoteFileRef {
                    rel_path: rel_path.to_string(),
                    blob_sha: g.1.clone(),
                    commit_sha: g.1.clone(),
                    etag: Some(format!("\"{}\"", g.1)),
                },
                content: g.0.clone(),
            })
        }

        fn push_file(&self, req: &PushRequest) -> Result<PushOutcome> {
            let mut g = self.state.lock().unwrap();
            if req.expected_blob_sha != g.1 {
                return Ok(PushOutcome::Conflict);
            }
            g.2 += 1;
            g.0 = req.new_content.clone();
            g.1 = format!("sha-{}", g.2);
            Ok(PushOutcome::Pushed {
                new_blob_sha: g.1.clone(),
                new_commit_sha: format!("commit-{}", g.2),
            })
        }
    }

    #[test]
    fn enforces_multiple_pull_sources_and_at_most_one_push_per_project() {
        let mut s = store();
        let proj = s.add_project("Unified", "", "blue").unwrap();

        let s1 = db::add_source(&s.conn, &NewGitSource::new("repo-a", "https://github.com/a/a")).unwrap();
        let s2 = db::add_source(&s.conn, &NewGitSource::new("repo-b", "https://github.com/b/b")).unwrap();
        let s3 = db::add_source(&s.conn, &NewGitSource::new("repo-c", "https://github.com/c/c")).unwrap();

        // Link s1 as pull+push, s2 and s3 as pull-only -> succeeds.
        db::link_project(&mut s.conn, proj, s1, true, false, PullMode::Mirror, SectionMode::Auto).unwrap();
        db::link_project(&mut s.conn, proj, s2, false, false, PullMode::Mirror, SectionMode::Auto).unwrap();
        db::link_project(&mut s.conn, proj, s3, false, false, PullMode::Mirror, SectionMode::Auto).unwrap();

        // Trying to add a SECOND push target without replace fails at SQLite constraint level.
        let err = db::link_project(&mut s.conn, proj, s2, true, false, PullMode::Mirror, SectionMode::Auto)
            .unwrap_err();
        assert!(err.to_string().contains("at most one git TODO repo"), "{err}");

        // Switching push target via `set_project_push_target` atomically demotes s1 and promotes s2.
        db::set_project_push_target(&mut s.conn, proj, Some(s2)).unwrap();
        let links = db::links_for_project(&s.conn, proj).unwrap();
        assert_eq!(links.len(), 3);
        assert_eq!(links.iter().filter(|l| l.can_push).count(), 1);
        assert_eq!(links.iter().find(|l| l.can_push).unwrap().source_id, s2);
    }

    #[test]
    fn multi_pull_single_push_never_leaks_pull_only_tasks_into_push_repo() {
        let mut s = store();
        let proj = s.add_project("Release", "", "blue").unwrap();

        let s_push_id = db::add_source(&s.conn, &NewGitSource::new("metis", "https://github.com/o/metis")).unwrap();
        let s_pull_id = db::add_source(&s.conn, &NewGitSource::new("planning", "https://github.com/o/planning")).unwrap();

        let l_push = db::link_project(&mut s.conn, proj, s_push_id, true, false, PullMode::Mirror, SectionMode::Prefix).unwrap();
        let l_pull = db::link_project(&mut s.conn, proj, s_pull_id, false, false, PullMode::Mirror, SectionMode::Prefix).unwrap();
        let _ = (l_push, l_pull);

        let remote_push = MemoryRemote::new(
            "# Metis\n\nIntro prose stays intact.\n\n## Easy\n- [ ] Ship feature\n- [ ] Write docs\n",
        );
        let remote_pull = MemoryRemote::new(
            "# Planning\n\n## Easy\n- [ ] Register domain\n",
        );

        // Initial pull from both repos into the same project.
        let r_push = remote_push.clone();
        let r_pull = remote_pull.clone();
        let rep = sync_project_with(&mut s, proj, false, move |src| {
            if src.name == "metis" {
                Ok(Box::new(r_push.clone()))
            } else {
                Ok(Box::new(r_pull.clone()))
            }
        })
        .unwrap();
        assert_eq!(rep.pulls.len(), 2);
        assert_eq!(s.items.iter().filter(|i| i.project_id == proj).count(), 3);

        // 1) Check off "Ship feature" (from push repo)
        let ship_id = s
            .items
            .iter()
            .find(|i| i.project_id == proj && i.content == "Ship feature")
            .unwrap()
            .id;
        s.set_checked(ship_id, true).unwrap();

        // 2) Check off "Register domain" (from pull-only repo)
        let dom_id = s
            .items
            .iter()
            .find(|i| i.project_id == proj && i.content == "Register domain")
            .unwrap()
            .id;
        s.set_checked(dom_id, true).unwrap();

        // 3) Create a brand-new task directly in Metis under `metis · Easy`
        let easy_sec = s
            .sections
            .iter()
            .find(|sec| sec.project_id == proj && sec.name == "metis · Easy")
            .unwrap()
            .id;
        let mut new_item = NewItem::new(proj, "Run release checklist");
        new_item.section_id = Some(easy_sec);
        s.add_item(new_item).unwrap();

        // Push!
        let push_rep = push_project(&mut s, proj, &remote_push, None, false).unwrap();
        assert_eq!(push_rep.updated, 1);
        assert_eq!(push_rep.added, 1);
        assert_eq!(push_rep.conflicts, 0);

        let pushed = remote_push.content();
        assert!(pushed.contains("Intro prose stays intact."));
        assert!(pushed.contains("- [x] Ship feature"));
        assert!(pushed.contains("- [ ] Write docs"));
        assert!(pushed.contains("- [ ] Run release checklist"));
        // Pull-only task MUST NOT leak into the push repo!
        assert!(!pushed.contains("Register domain"));
        // Pull-only repo was never mutated.
        assert!(remote_pull.content().contains("- [ ] Register domain"));
    }

    #[test]
    fn three_way_merge_handles_concurrent_remote_edit_and_detects_conflict() {
        let mut s = store();
        let proj = s.add_project("App", "", "blue").unwrap();
        let sid = db::add_source(&s.conn, &NewGitSource::new("app", "https://github.com/o/app")).unwrap();
        db::link_project(&mut s.conn, proj, sid, true, false, PullMode::Mirror, SectionMode::Auto).unwrap();
        let src = db::get_source(&s.conn, sid).unwrap().unwrap();
        let link = db::links_for_project(&s.conn, proj).unwrap()[0].clone();

        let remote = MemoryRemote::new("## Tasks\n- [ ] Task A\n- [ ] Task B\n");
        pull_link(&mut s, &src, &link, &remote, false).unwrap();

        // Remote checks off Task B; local checks off Task A -> clean 3-way merge!
        remote.overwrite("## Tasks\n- [ ] Task A\n- [x] Task B\n");
        let a_id = s.items.iter().find(|i| i.content == "Task A").unwrap().id;
        s.set_checked(a_id, true).unwrap();

        let push_rep = push_project(&mut s, proj, &remote, None, false).unwrap();
        assert_eq!(push_rep.conflicts, 0);
        assert_eq!(remote.content(), "## Tasks\n- [x] Task A\n- [x] Task B\n");
        // Local store also absorbed remote's Task B completion!
        assert!(s.items.iter().find(|i| i.content == "Task B").unwrap().checked);

        // Now both sides rename Task A differently -> Ask conflict policy pauses push.
        remote.overwrite("## Tasks\n- [x] Task A remote\n- [x] Task B\n");
        let mut a = s.item(a_id).unwrap().clone();
        a.content = "Task A local".into();
        s.update_item(&a).unwrap();

        let conflict_rep = push_project(&mut s, proj, &remote, None, false).unwrap();
        assert_eq!(conflict_rep.conflicts, 1);
        // Remote was not overwritten.
        assert!(remote.content().contains("Task A remote"));
        assert_eq!(db::pending_conflicts_for_project(&s.conn, proj).unwrap(), 1);
        let prov = db::item_provenance(&s.conn, a_id).unwrap().unwrap();
        assert_eq!(prov.map.conflict_state.as_deref(), Some("pending"));
        assert_eq!(prov.map.remote_title.as_deref(), Some("Task A remote"));

        // Resolve conflict by choosing Keep Mine, then push succeeds cleanly!
        resolve_item_conflict(&mut s, a_id, true).unwrap();
        assert_eq!(db::pending_conflicts_for_project(&s.conn, proj).unwrap(), 0);
        let resolved_push = push_project(&mut s, proj, &remote, None, false).unwrap();
        assert_eq!(resolved_push.conflicts, 0);
        assert_eq!(resolved_push.updated, 1);
        assert!(remote.content().contains("Task A local"));
    }

    #[test]
    fn monorepo_glob_pulls_multiple_todo_files_with_prefixed_sections() {
        struct GlobRemote(BTreeMap<String, String>);
        impl GitTransport for GlobRemote {
            fn list_matching_files(&self, glob: &str) -> Result<Vec<String>> {
                Ok(self
                    .0
                    .keys()
                    .filter(|p| transport::glob_matches(glob, p))
                    .cloned()
                    .collect())
            }
            fn fetch_file(
                &self,
                rel_path: &str,
                _etag: Option<&str>,
                _known_sha: Option<&str>,
            ) -> Result<FetchResult> {
                let body = self.0.get(rel_path).unwrap().clone();
                Ok(FetchResult::Updated {
                    file: transport::RemoteFileRef {
                        rel_path: rel_path.to_string(),
                        blob_sha: format!("sha-{rel_path}"),
                        commit_sha: "c1".into(),
                        etag: None,
                    },
                    content: body,
                })
            }
            fn push_file(&self, _req: &PushRequest) -> Result<PushOutcome> {
                unreachable!()
            }
        }

        let mut files = BTreeMap::new();
        files.insert(
            "QuietkeyLabs/TODO.md".into(),
            "## Easy\n- [ ] Register quietkeylabs.com\n".into(),
        );
        files.insert(
            "hkxlabs/TODO.md".into(),
            "## Easy\n- [ ] Register hkxlabs.com\n".into(),
        );
        files.insert("README.md".into(), "# Not a TODO\n".into());
        let remote = GlobRemote(files);

        let mut s = store();
        let proj = s.add_project("Orgs", "", "blue").unwrap();
        let mut src_new = NewGitSource::new("planning", "https://github.com/o/planning");
        src_new.path_glob = "*/TODO.md".into();
        let sid = db::add_source(&s.conn, &src_new).unwrap();
        db::link_project(&mut s.conn, proj, sid, false, false, PullMode::Mirror, SectionMode::Auto).unwrap();
        let src = db::get_source(&s.conn, sid).unwrap().unwrap();
        let link = db::links_for_project(&s.conn, proj).unwrap()[0].clone();

        let rep = pull_link(&mut s, &src, &link, &remote, false).unwrap();
        assert_eq!(rep.added, 2);
        let sec_names: Vec<&str> = s
            .sections_of(proj)
            .into_iter()
            .map(|sec| sec.name.as_str())
            .collect();
        assert!(sec_names.contains(&"planning/QuietkeyLabs · Easy"), "{sec_names:?}");
        assert!(sec_names.contains(&"planning/hkxlabs · Easy"), "{sec_names:?}");
    }

    #[test]
    fn default_daily_midnight_schedule_selects_due_sources() {
        let s = store();
        let src = NewGitSource::new("daily-repo", "https://github.com/o/r");
        assert_eq!(src.schedule_kind, ScheduleKind::Daily);
        assert_eq!(src.daily_time, "00:00");
        let id = db::add_source(&s.conn, &src).unwrap();

        let mut manual = NewGitSource::new("manual-repo", "https://github.com/o/m");
        manual.schedule_kind = ScheduleKind::Manual;
        db::add_source(&s.conn, &manual).unwrap();

        let morning = NaiveDate::from_ymd_opt(2026, 12, 31)
            .unwrap()
            .and_hms_opt(8, 0, 0)
            .unwrap();
        let due = due_sources(&s, SyncSchedule::default(), morning).unwrap();
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].id, id);

        // After syncing today, not due again until next 00:00.
        db::record_source_sync(&s.conn, id, Some("2026-12-31T08:00:00"), None).unwrap();
        assert!(due_sources(&s, SyncSchedule::default(), morning).unwrap().is_empty());

        let next_midnight = NaiveDate::from_ymd_opt(2027, 1, 1)
            .unwrap()
            .and_hms_opt(0, 0, 0)
            .unwrap();
        assert_eq!(
            due_sources(&s, SyncSchedule::default(), next_midnight)
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn fake_github_http_server_round_trips_pull_and_push() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let addr = server.server_addr().to_ip().unwrap();
        let state = Arc::new(Mutex::new((
            "## Backlog\n- [ ] Wire HTTP transport\n".to_string(),
            "blob-v1".to_string(),
        )));
        let srv_state = state.clone();

        let handle = std::thread::spawn(move || {
            for _ in 0..3 {
                let Ok(mut req) = server.recv() else { break };
                let method = req.method().as_str().to_string();
                if method == "GET" {
                    let (content, sha) = srv_state.lock().unwrap().clone();
                    let body = json!({
                        "sha": sha,
                        "content": BASE64.encode(content.as_bytes()),
                    })
                    .to_string();
                    let resp = tiny_http::Response::from_string(body).with_header(
                        tiny_http::Header::from_bytes(&b"Content-Type"[..], &b"application/json"[..])
                            .unwrap(),
                    );
                    let _ = req.respond(resp);
                } else if method == "PUT" {
                    let mut raw = String::new();
                    let _ = req.as_reader().read_to_string(&mut raw);
                    let val: serde_json::Value = serde_json::from_str(&raw).unwrap();
                    let decoded = String::from_utf8(
                        BASE64
                            .decode(val["content"].as_str().unwrap().as_bytes())
                            .unwrap(),
                    )
                    .unwrap();
                    let mut g = srv_state.lock().unwrap();
                    g.0 = decoded;
                    g.1 = "blob-v2".into();
                    let body = json!({
                        "content": { "sha": "blob-v2" },
                        "commit": { "sha": "commit-abc" },
                    })
                    .to_string();
                    let resp = tiny_http::Response::from_string(body).with_header(
                        tiny_http::Header::from_bytes(&b"Content-Type"[..], &b"application/json"[..])
                            .unwrap(),
                    );
                    let _ = req.respond(resp);
                }
            }
        });

        let mut s = store();
        let proj = s.add_project("HttpTest", "", "blue").unwrap();
        let mut src_new = NewGitSource::new("mock-gh", format!("http://{addr}/alice/metis"));
        src_new.provider = Provider::Github;
        let sid = db::add_source(&s.conn, &src_new).unwrap();
        db::link_project(&mut s.conn, proj, sid, true, false, PullMode::Mirror, SectionMode::Auto).unwrap();
        let src = db::get_source(&s.conn, sid).unwrap().unwrap();
        let link = db::links_for_project(&s.conn, proj).unwrap()[0].clone();

        let tr = ForgeHttpTransport::from_source(&src, Some("fake-pat".into())).unwrap();

        // 1. Pull over HTTP.
        let pr = pull_link(&mut s, &src, &link, &tr, false).unwrap();
        assert_eq!(pr.added, 1);

        // 2. Check off locally and push over HTTP.
        let tid = s
            .items
            .iter()
            .find(|i| i.content == "Wire HTTP transport")
            .unwrap()
            .id;
        s.set_checked(tid, true).unwrap();

        let push_r = push_project(&mut s, proj, &tr, None, false).unwrap();
        assert_eq!(push_r.updated, 1);
        assert_eq!(push_r.commit_sha.as_deref(), Some("commit-abc"));

        handle.join().unwrap();
        assert_eq!(
            state.lock().unwrap().0,
            "## Backlog\n- [x] Wire HTTP transport\n"
        );
    }
}
