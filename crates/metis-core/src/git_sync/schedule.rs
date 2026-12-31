//! Sync schedules for remote Git TODO sources (`doc/GIT-SYNC.md` §3).
//!
//! Supported schedules:
//! - `manual`: never runs automatically; user clicks Sync Now or runs `metis git sync`.
//! - `daily` at `HH:MM` (default **`00:00`** local midnight): runs once per local
//!   calendar day at `HH:MM`, with **missed-window catch-up** if the app or
//!   machine was closed/asleep across the boundary.
//! - `interval` every `N` minutes (≥ 5m): periodic background sync.

use anyhow::{Result, anyhow, bail};
use chrono::{Duration, NaiveDateTime, NaiveTime};
use serde::{Deserialize, Serialize};

use crate::git_sync::db::{GitSource, ScheduleKind};

/// Minimum periodic interval to avoid hammering forge APIs.
pub const MIN_INTERVAL_MINS: u32 = 5;

/// Effective resolved sync schedule for a source.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum SyncSchedule {
    Manual,
    Daily {
        /// `HH:MM` in local time (default `"00:00"`).
        hour: u32,
        minute: u32,
    },
    Interval {
        minutes: u32,
    },
}

impl Default for SyncSchedule {
    fn default() -> Self {
        Self::daily_midnight()
    }
}

impl SyncSchedule {
    /// Default schedule: daily at 00:00 local midnight.
    pub const fn daily_midnight() -> Self {
        Self::Daily { hour: 0, minute: 0 }
    }

    pub fn daily_time(self) -> Option<NaiveTime> {
        match self {
            Self::Daily { hour, minute } => NaiveTime::from_hms_opt(hour, minute, 0),
            _ => None,
        }
    }

    pub fn format_cli(self) -> String {
        match self {
            Self::Manual => "manual".into(),
            Self::Daily { hour, minute } => format!("daily:{hour:02}:{minute:02}"),
            Self::Interval { minutes } if minutes % 60 == 0 => format!("every:{}h", minutes / 60),
            Self::Interval { minutes } => format!("every:{minutes}m"),
        }
    }
}

/// Parse a CLI/config schedule specification:
/// - `manual`
/// - `daily` (implies `00:00`) or `daily:HH:MM`
/// - `every:Nm` or `every:Nh` (e.g. `every:15m`, `every:1h`, `every:6h`)
pub fn parse_schedule(spec: &str) -> Result<SyncSchedule> {
    let s = spec.trim().to_ascii_lowercase();
    if s == "manual" || s == "off" {
        return Ok(SyncSchedule::Manual);
    }
    if s == "daily" {
        return Ok(SyncSchedule::daily_midnight());
    }
    if let Some(rest) = s.strip_prefix("daily:") {
        let t = parse_hhmm(rest)?;
        return Ok(SyncSchedule::Daily {
            hour: chrono::Timelike::hour(&t),
            minute: chrono::Timelike::minute(&t),
        });
    }
    if let Some(rest) = s.strip_prefix("every:") {
        let minutes = if let Some(h) = rest.strip_suffix('h') {
            let hours: u32 = h
                .parse()
                .map_err(|_| anyhow!("invalid hours in schedule “{spec}”"))?;
            hours.saturating_mul(60)
        } else if let Some(m) = rest.strip_suffix('m') {
            m.parse::<u32>()
                .map_err(|_| anyhow!("invalid minutes in schedule “{spec}”"))?
        } else {
            rest.parse::<u32>()
                .map_err(|_| anyhow!("invalid interval in schedule “{spec}” (use e.g. every:15m or every:1h)"))?
        };
        if minutes < MIN_INTERVAL_MINS {
            bail!("periodic sync interval must be at least {MIN_INTERVAL_MINS} minutes");
        }
        return Ok(SyncSchedule::Interval { minutes });
    }
    bail!("unknown schedule “{spec}” (expected manual, daily, daily:HH:MM, every:15m, every:1h)")
}

pub fn parse_hhmm(s: &str) -> Result<NaiveTime> {
    NaiveTime::parse_from_str(s.trim(), "%H:%M")
        .map_err(|_| anyhow!("not a time in HH:MM 24-hour format: “{s}”"))
}

/// Resolve a source's effective schedule given the global default schedule.
pub fn resolve(source: &GitSource, global_default: SyncSchedule) -> SyncSchedule {
    match source.schedule_kind {
        ScheduleKind::Inherit => global_default,
        ScheduleKind::Manual => SyncSchedule::Manual,
        ScheduleKind::Daily => match parse_hhmm(&source.daily_time) {
            Ok(t) => SyncSchedule::Daily {
                hour: chrono::Timelike::hour(&t),
                minute: chrono::Timelike::minute(&t),
            },
            Err(_) => SyncSchedule::daily_midnight(),
        },
        ScheduleKind::Interval => SyncSchedule::Interval {
            minutes: source.interval_mins.max(MIN_INTERVAL_MINS),
        },
    }
}

/// Parse a stored ISO-8601 local timestamp (`YYYY-MM-DDTHH:MM:SS`).
pub fn parse_timestamp(s: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(s.trim(), "%Y-%m-%dT%H:%M:%S").ok()
}

/// Whether a source with `schedule` is due to sync at `now` (local time),
/// given its `last_synced_at`.
///
/// For `Daily { hour, minute }` (default `00:00`): computes the most recent
/// boundary `<= now`. If `last_synced_at` is `None` or strictly before that
/// boundary, returns `true`. This handles both firing at `00:00` when the app
/// is open and catching up on the next launch if the computer was asleep.
pub fn is_due(
    schedule: SyncSchedule,
    last_synced_at: Option<NaiveDateTime>,
    now: NaiveDateTime,
) -> bool {
    match schedule {
        SyncSchedule::Manual => false,
        SyncSchedule::Daily { hour, minute } => {
            let target = NaiveTime::from_hms_opt(hour, minute, 0)
                .unwrap_or(NaiveTime::MIN);
            let today_boundary = now.date().and_time(target);
            let latest_boundary = if now >= today_boundary {
                today_boundary
            } else {
                (now.date() - Duration::days(1)).and_time(target)
            };
            match last_synced_at {
                None => true,
                Some(last) => last < latest_boundary,
            }
        }
        SyncSchedule::Interval { minutes } => match last_synced_at {
            None => true,
            Some(last) => now - last >= Duration::minutes(minutes.max(MIN_INTERVAL_MINS) as i64),
        },
    }
}

/// Next scheduled sync time at or after `now`, or `None` for `Manual`.
pub fn next_due_at(
    schedule: SyncSchedule,
    last_synced_at: Option<NaiveDateTime>,
    now: NaiveDateTime,
) -> Option<NaiveDateTime> {
    if is_due(schedule, last_synced_at, now) {
        return Some(now);
    }
    match schedule {
        SyncSchedule::Manual => None,
        SyncSchedule::Daily { hour, minute } => {
            let target = NaiveTime::from_hms_opt(hour, minute, 0).unwrap_or(NaiveTime::MIN);
            let today_boundary = now.date().and_time(target);
            if now < today_boundary {
                Some(today_boundary)
            } else {
                Some((now.date() + Duration::days(1)).and_time(target))
            }
        }
        SyncSchedule::Interval { minutes } => {
            let last = last_synced_at.unwrap_or(now);
            Some(last + Duration::minutes(minutes.max(MIN_INTERVAL_MINS) as i64))
        }
    }
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::*;

    fn dt(y: i32, m: u32, d: u32, h: u32, min: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(y, m, d)
            .unwrap()
            .and_hms_opt(h, min, 0)
            .unwrap()
    }

    #[test]
    fn daily_midnight_catches_up_after_sleep_and_skips_same_day() {
        let sched = SyncSchedule::default();
        assert_eq!(sched, SyncSchedule::Daily { hour: 0, minute: 0 });
        assert_eq!(sched.format_cli(), "daily:00:00");

        // Never synced -> due immediately.
        assert!(is_due(sched, None, dt(2026, 12, 31, 9, 15)));

        // Synced yesterday at 23:50 -> missed 00:00 -> catches up at 09:15.
        assert!(is_due(
            sched,
            Some(dt(2026, 12, 30, 23, 50)),
            dt(2026, 12, 31, 9, 15)
        ));

        // Synced today at 00:00 -> not due at 09:15; next due tomorrow 00:00.
        assert!(!is_due(
            sched,
            Some(dt(2026, 12, 31, 0, 0)),
            dt(2026, 12, 31, 9, 15)
        ));
        assert_eq!(
            next_due_at(
                sched,
                Some(dt(2026, 12, 31, 0, 0)),
                dt(2026, 12, 31, 9, 15)
            ),
            Some(dt(2027, 1, 1, 0, 0))
        );
    }

    #[test]
    fn daily_custom_time_and_interval_and_manual() {
        let daily8 = parse_schedule("daily:08:30").unwrap();
        // Before 08:30 today, synced yesterday at 09:00 -> not due yet.
        assert!(!is_due(
            daily8,
            Some(dt(2026, 12, 30, 9, 0)),
            dt(2026, 12, 31, 8, 15)
        ));
        // At 08:30 today -> due.
        assert!(is_due(
            daily8,
            Some(dt(2026, 12, 30, 9, 0)),
            dt(2026, 12, 31, 8, 30)
        ));

        let every15 = parse_schedule("every:15m").unwrap();
        assert!(!is_due(
            every15,
            Some(dt(2026, 12, 31, 10, 0)),
            dt(2026, 12, 31, 10, 14)
        ));
        assert!(is_due(
            every15,
            Some(dt(2026, 12, 31, 10, 0)),
            dt(2026, 12, 31, 10, 15)
        ));

        assert!(!is_due(SyncSchedule::Manual, None, dt(2026, 12, 31, 10, 0)));
        assert_eq!(next_due_at(SyncSchedule::Manual, None, dt(2026, 12, 31, 10, 0)), None);
        assert!(parse_schedule("every:2m").is_err());
    }
}
