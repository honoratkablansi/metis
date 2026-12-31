//! Remote Git TODO sync bindings for Android (`doc/GIT-SYNC.md`, phase G4).
//!
//! Shares the exact same `metis_core::git_sync` schema, N-pull / ≤1-push per
//! project topology, 00:00 daily / periodic scheduler, minimal-diff Markdown
//! patcher, and `ureq` Forge HTTP transport as the desktop app. Tokens are
//! kept in the Android Keystore via [`crate::teams::set_secret_vault`].

use metis_core::git_sync::db::{
    NewGitSource, Provider, PullMode, PushPolicy, ScheduleKind, SectionMode,
};
use metis_core::git_sync::schedule::{self, SyncSchedule};
use metis_core::git_sync::{self, db, transport};
use metis_core::store::now;

use crate::{MetisCore, Result, fail};

#[derive(Debug, Clone, uniffi::Record)]
pub struct GitSourceRecord {
    pub id: i64,
    pub name: String,
    pub repo_url: String,
    pub provider: String,
    pub branch: String,
    pub push_branch: Option<String>,
    pub path_glob: String,
    /// Effective CLI schedule string (`daily:00:00`, `every:15m`, `manual`).
    pub schedule: String,
    pub push_policy: String,
    pub has_token: bool,
    pub enabled: bool,
    pub last_synced_at: Option<String>,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct ProjectGitLinkRecord {
    pub id: i64,
    pub project_id: i64,
    pub source_id: i64,
    pub source_name: String,
    pub path_glob: String,
    pub can_push: bool,
    pub pull_mode: String,
    pub section_mode: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct TaskGitProvenanceRecord {
    pub source_id: i64,
    pub source_name: String,
    pub repo_url: String,
    pub branch: String,
    pub rel_path: String,
    pub line: Option<i32>,
    pub can_push: bool,
    pub has_conflict: bool,
    pub remote_title: Option<String>,
    pub remote_checked: Option<bool>,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct GitSyncSummaryRecord {
    pub pulled_new: i32,
    pub pulled_updated: i32,
    pub pushed_changes: i32,
    pub conflicts: i32,
    pub errors: Vec<String>,
}

fn schedule_spec_to_db(spec: &str) -> anyhow::Result<(ScheduleKind, String, u32)> {
    if spec.trim().eq_ignore_ascii_case("inherit") {
        return Ok((ScheduleKind::Inherit, "00:00".into(), 60));
    }
    match schedule::parse_schedule(spec)? {
        SyncSchedule::Manual => Ok((ScheduleKind::Manual, "00:00".into(), 60)),
        SyncSchedule::Daily { hour, minute } => {
            Ok((ScheduleKind::Daily, format!("{hour:02}:{minute:02}"), 60))
        }
        SyncSchedule::Interval { minutes } => Ok((ScheduleKind::Interval, "00:00".into(), minutes)),
    }
}

#[uniffi::export]
impl MetisCore {
    pub fn git_sources(&self) -> Result<Vec<GitSourceRecord>> {
        let g = self.lock();
        let default_sched = g.settings.git_sync.default_schedule;
        let sources = db::list_sources(&g.store.conn)?;
        Ok(sources
            .into_iter()
            .map(|s| {
                let eff = schedule::resolve(&s, default_sched);
                GitSourceRecord {
                    id: s.id,
                    name: s.name,
                    repo_url: s.repo_url,
                    provider: s.provider.as_str().into(),
                    branch: s.branch,
                    push_branch: s.push_branch,
                    path_glob: s.path_glob,
                    schedule: eff.format_cli(),
                    push_policy: s.push_policy.as_str().into(),
                    has_token: s.keyring_ref.is_some(),
                    enabled: s.enabled,
                    last_synced_at: s.last_synced_at,
                    last_error: s.last_error,
                }
            })
            .collect())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add_git_source(
        &self,
        name: String,
        repo_url: String,
        provider: String,
        branch: String,
        path_glob: String,
        schedule_spec: String,
        push_policy: String,
        token: Option<String>,
    ) -> Result<i64> {
        let prov = Provider::parse(&provider)?;
        transport::resolve_provider(&repo_url, prov)?;
        let (sched_kind, daily_time, interval_mins) = if schedule_spec.trim().is_empty() {
            (ScheduleKind::Daily, "00:00".into(), 60)
        } else {
            schedule_spec_to_db(&schedule_spec)?
        };
        let pp = if push_policy.trim().is_empty() {
            PushPolicy::OnSchedule
        } else {
            PushPolicy::parse(&push_policy)?
        };
        let mut new_src = NewGitSource::new(name, repo_url);
        new_src.provider = prov;
        if !branch.trim().is_empty() {
            new_src.branch = branch;
        }
        if !path_glob.trim().is_empty() {
            new_src.path_glob = path_glob;
        }
        new_src.schedule_kind = sched_kind;
        new_src.daily_time = daily_time;
        new_src.interval_mins = interval_mins;
        new_src.push_policy = pp;

        let g = self.lock();
        let id = db::add_source(&g.store.conn, &new_src)?;
        if let Some(tok) = token.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let acc = transport::store_token(id, tok)?;
            db::set_source_keyring_ref(&g.store.conn, id, Some(&acc))?;
        }
        Ok(id)
    }

    pub fn update_git_source_schedule(&self, source_id: i64, schedule_spec: String) -> Result<()> {
        let (kind, daily_time, interval_mins) = schedule_spec_to_db(&schedule_spec)?;
        let g = self.lock();
        db::update_source_schedule(&g.store.conn, source_id, kind, &daily_time, interval_mins)?;
        Ok(())
    }

    pub fn remove_git_source(&self, source_id: i64) -> Result<()> {
        let g = self.lock();
        if let Some(src) = db::get_source(&g.store.conn, source_id)?
            && let Some(acc) = src.keyring_ref.as_deref()
        {
            transport::delete_token(acc);
        }
        db::remove_source(&g.store.conn, source_id)?;
        Ok(())
    }

    pub fn project_git_links(&self, project_id: i64) -> Result<Vec<ProjectGitLinkRecord>> {
        let g = self.lock();
        let links = db::links_for_project(&g.store.conn, project_id)?;
        let sources = db::list_sources(&g.store.conn)?;
        Ok(links
            .into_iter()
            .filter_map(|l| {
                let src = sources.iter().find(|s| s.id == l.source_id)?;
                Some(ProjectGitLinkRecord {
                    id: l.id,
                    project_id: l.project_id,
                    source_id: l.source_id,
                    source_name: src.name.clone(),
                    path_glob: src.path_glob.clone(),
                    can_push: l.can_push,
                    pull_mode: l.pull_mode.as_str().into(),
                    section_mode: l.section_mode.as_str().into(),
                    enabled: l.enabled,
                })
            })
            .collect())
    }

    /// Link a Git TODO source to `project_id`. Multiple pull links are allowed;
    /// at most one push target per project is enforced by SQLite unless
    /// `replace_existing_push` is true.
    pub fn link_project_git(
        &self,
        project_id: i64,
        source_id: i64,
        can_push: bool,
        replace_existing_push: bool,
        pull_mode: String,
        section_mode: String,
    ) -> Result<i64> {
        let pm = if pull_mode.trim().is_empty() {
            PullMode::Mirror
        } else {
            PullMode::parse(&pull_mode)?
        };
        let sm = if section_mode.trim().is_empty() {
            SectionMode::Auto
        } else {
            SectionMode::parse(&section_mode)?
        };
        let mut g = self.lock();
        Ok(db::link_project(
            &mut g.store.conn,
            project_id,
            source_id,
            can_push,
            replace_existing_push,
            pm,
            sm,
        )?)
    }

    pub fn set_project_git_push_target(
        &self,
        project_id: i64,
        source_id: Option<i64>,
    ) -> Result<()> {
        let mut g = self.lock();
        db::set_project_push_target(&mut g.store.conn, project_id, source_id)?;
        Ok(())
    }

    pub fn unlink_project_git(&self, project_id: i64, source_id: i64) -> Result<bool> {
        let g = self.lock();
        Ok(db::unlink_project(&g.store.conn, project_id, source_id)?)
    }

    pub fn task_git_provenance(&self, item_id: i64) -> Result<Option<TaskGitProvenanceRecord>> {
        let g = self.lock();
        Ok(db::item_provenance(&g.store.conn, item_id)?.map(|p| TaskGitProvenanceRecord {
            source_id: p.source_id,
            source_name: p.source_name,
            repo_url: p.repo_url,
            branch: p.branch,
            rel_path: p.rel_path,
            line: p.map.base_line.map(|n| (n + 1) as i32),
            can_push: p.can_push,
            has_conflict: p.map.conflict_state.as_deref() == Some("pending"),
            remote_title: p.map.remote_title,
            remote_checked: p.map.remote_checked,
        }))
    }

    pub fn resolve_task_git_conflict(&self, item_id: i64, keep_mine: bool) -> Result<()> {
        let mut g = self.lock();
        git_sync::resolve_item_conflict(&mut g.store, item_id, keep_mine)?;
        Ok(())
    }

    /// Sync one project (pull all linked repos and/or push to the single push target).
    pub fn sync_project_git(
        &self,
        project_id: i64,
        do_pull: bool,
        do_push: bool,
    ) -> Result<GitSyncSummaryRecord> {
        let mut g = self.lock();
        let links = db::links_for_project(&g.store.conn, project_id)?;
        if links.is_empty() {
            return Err(fail("no git TODO repos linked to this project"));
        }
        let mut summary = GitSyncSummaryRecord {
            pulled_new: 0,
            pulled_updated: 0,
            pushed_changes: 0,
            conflicts: 0,
            errors: vec![],
        };
        if do_pull {
            for link in &links {
                if !link.enabled {
                    continue;
                }
                let Some(src) = db::get_source(&g.store.conn, link.source_id)? else {
                    continue;
                };
                if !src.enabled {
                    continue;
                }
                match git_sync::transport_for_source(&src)
                    .and_then(|tr| git_sync::pull_link(&mut g.store, &src, link, tr.as_ref(), false))
                {
                    Ok(rep) => {
                        summary.pulled_new += rep.added as i32;
                        summary.pulled_updated += rep.updated as i32;
                    }
                    Err(err) => {
                        let _ = db::record_source_sync(
                            &g.store.conn,
                            src.id,
                            None,
                            Some(&err.to_string()),
                        );
                        summary.errors.push(format!("{}: {err}", src.name));
                    }
                }
            }
        }
        if do_push
            && let Some(push_l) = links.iter().find(|l| l.can_push && l.enabled)
            && let Some(src) = db::get_source(&g.store.conn, push_l.source_id)?
            && src.enabled
        {
            match git_sync::transport_for_source(&src)
                .and_then(|tr| git_sync::push_link(&mut g.store, &src, push_l, tr.as_ref(), None, false))
            {
                Ok(rep) => {
                    summary.pushed_changes += (rep.updated + rep.added + rep.deleted) as i32;
                    summary.conflicts += rep.conflicts as i32;
                }
                Err(err) => {
                    let _ = db::record_source_sync(
                        &g.store.conn,
                        src.id,
                        None,
                        Some(&err.to_string()),
                    );
                    summary.errors.push(format!("push {}: {err}", src.name));
                }
            }
        }
        Ok(summary)
    }

    /// Entry point for Android `WorkManager` periodic / daily `00:00` background sync.
    pub fn sync_due_git_sources(&self) -> Result<GitSyncSummaryRecord> {
        let project_ids: Vec<i64> = {
            let g = self.lock();
            let due = git_sync::due_sources(
                &g.store,
                g.settings.git_sync.default_schedule,
                now(),
            )?;
            let mut pids = Vec::new();
            for src in due {
                for l in db::links_for_source(&g.store.conn, src.id)? {
                    if l.enabled && !pids.contains(&l.project_id) {
                        pids.push(l.project_id);
                    }
                }
            }
            pids
        };
        let mut total = GitSyncSummaryRecord {
            pulled_new: 0,
            pulled_updated: 0,
            pushed_changes: 0,
            conflicts: 0,
            errors: vec![],
        };
        for pid in project_ids {
            let part = self.sync_project_git(pid, true, true)?;
            total.pulled_new += part.pulled_new;
            total.pulled_updated += part.pulled_updated;
            total.pushed_changes += part.pushed_changes;
            total.conflicts += part.conflicts;
            total.errors.extend(part.errors);
        }
        Ok(total)
    }
}

#[cfg(test)]
mod tests {
    use crate::tests::core;

    #[test]
    fn ffi_enforces_multi_pull_single_push_and_midnight_default_schedule() {
        let (c, _dir, _guard) = core();
        let pid = c
            .add_project("AndroidProj".into(), "".into(), "blue".into(), None)
            .unwrap();

        let s1 = c
            .add_git_source(
                "metis".into(),
                "https://github.com/honoratkablansi/metis".into(),
                "auto".into(),
                "main".into(),
                "TODO.md".into(),
                "".into(), // defaults to daily:00:00
                "".into(),
                None,
            )
            .unwrap();
        let s2 = c
            .add_git_source(
                "planning".into(),
                "https://github.com/honoratkablansi/planning".into(),
                "auto".into(),
                "main".into(),
                "*/TODO.md".into(),
                "every:30m".into(),
                "debounced".into(),
                None,
            )
            .unwrap();

        let sources = c.git_sources().unwrap();
        assert_eq!(sources.len(), 2);
        assert_eq!(
            sources.iter().find(|s| s.id == s1).unwrap().schedule,
            "daily:00:00"
        );
        assert_eq!(
            sources.iter().find(|s| s.id == s2).unwrap().schedule,
            "every:30m"
        );

        c.link_project_git(pid, s1, true, false, "".into(), "".into()).unwrap();
        c.link_project_git(pid, s2, false, false, "".into(), "".into()).unwrap();

        // Second push target refused unless replace_existing_push = true.
        assert!(c.link_project_git(pid, s2, true, false, "".into(), "".into()).is_err());

        // Switching push target succeeds.
        c.set_project_git_push_target(pid, Some(s2)).unwrap();
        let links = c.project_git_links(pid).unwrap();
        assert_eq!(links.len(), 2);
        assert_eq!(links.iter().filter(|l| l.can_push).count(), 1);
        assert_eq!(links.iter().find(|l| l.can_push).unwrap().source_id, s2);
    }
}
