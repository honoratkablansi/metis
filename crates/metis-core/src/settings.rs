//! User preferences.
//!
//! Follows the pages of the Preferences dialog. Values persist as JSON in
//! `$XDG_CONFIG_HOME/metis/settings.json`; unknown or missing keys fall back to
//! the defaults.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::style::{Appearance, StyleSet};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProjectsSortBy {
    #[default]
    Custom,
    Alphabetically,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SortDirection {
    Ascending,
    #[default]
    Descending,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ClockFormat {
    #[default]
    H24,
    H12,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum StartOfWeek {
    Sunday,
    #[default]
    Monday,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CompleteTask {
    #[default]
    Instantly,
    WithUndo,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum NewTaskPosition {
    Start,
    #[default]
    End,
}

/// "Automatic reminders" choices, in minutes before the due time.
pub const AUTO_REMINDER_CHOICES: [(&str, i64); 7] = [
    ("At due time", 0),
    ("10 minutes before", 10),
    ("30 minutes before", 30),
    ("45 minutes before", 45),
    ("1 hour before", 60),
    ("2 hours before", 120),
    ("3 hours before", 180),
];

/// Every view that can appear in the sidebar's filter area.
pub const ALL_VIEWS: [&str; 11] = [
    "inbox",
    "today",
    "scheduled",
    "labels",
    "pinboard",
    "completed",
    "tomorrow",
    "anytime",
    "unlabeled",
    "all-items",
    "habits",
];

pub fn view_title(view: &str) -> &'static str {
    match view {
        "inbox" => "Inbox",
        "today" => "Today",
        "scheduled" => "Scheduled",
        "labels" => "Labels",
        "pinboard" => "Pinboard",
        "completed" => "Completed",
        "tomorrow" => "Tomorrow",
        "anytime" => "Anytime",
        "unlabeled" => "Unlabeled",
        "all-items" => "All Tasks",
        "habits" => "Habits",
        _ => "Unknown",
    }
}

pub fn view_icon(view: &str) -> &'static str {
    match view {
        "inbox" => "inbox",
        "today" => "star",
        "scheduled" => "calendar-days",
        "labels" => "tag",
        "pinboard" => "pin",
        "completed" => "circle-check",
        "tomorrow" => "sun",
        "anytime" => "layout-grid",
        "unlabeled" => "tag",
        "all-items" => "list",
        "habits" => "target",
        _ => "inbox",
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    // Home View
    pub home_view: String,

    // General → Projects
    pub projects_sort_by: ProjectsSortBy,
    pub projects_ordered: SortDirection,
    // General → DE Integration
    pub run_on_startup: bool,
    pub run_in_background: bool,
    // General → Date and Time
    pub clock_format: ClockFormat,
    pub start_week: StartOfWeek,
    pub smart_date_recognition: bool,

    // Task Settings
    pub complete_task: CompleteTask,
    /// 1–3, or 4 for "None".
    pub default_priority: u8,
    pub underline_completed_tasks: bool,
    pub new_tasks_position: NewTaskPosition,
    pub always_show_completed_subtasks: bool,
    pub task_complete_tone: bool,
    pub open_task_sidebar: bool,
    pub attention_at_one: bool,
    pub enable_markdown_formatting: bool,
    pub always_show_details_sidebar: bool,
    pub spell_checking_enabled: bool,
    // Task Settings → Reminders
    pub automatic_reminders_enabled: bool,
    /// Index into [`AUTO_REMINDER_CHOICES`].
    pub automatic_reminders: usize,

    // Sidebar
    pub show_tasks_count: bool,
    /// Sidebar width in px.
    pub pane_position: f32,
    pub filters_list_view: bool,
    /// Visible views, in display order.
    pub views_order_visible: Vec<String>,
    /// Whether "habits" was added to `views_order_visible` once, for settings
    /// written before Habits existed (missing key = false = not yet).
    #[serde(default)]
    pub habits_view_added: bool,
    /// Seal last week's habits on Midnight once it's over (needs Notarize).
    pub habits_auto_seal: bool,

    // Appearance
    /// Palette + icon family (Midnight Mono by default).
    pub style_set: StyleSet,
    pub system_appearance: bool,
    pub appearance: Appearance,
    pub use_system_accent: bool,
    pub accent: String,
    pub font_scale: f64,

    // Calendar Events
    pub calendar_enabled: bool,

    // Quick Add
    pub quick_add_save_last_project: bool,
    pub quick_add_keep_properties: bool,
    pub quick_add_create_more: bool,
    pub quick_add_last_project: Option<i64>,

    // Backups
    pub backup_automatic: bool,
    pub backup_max_count: u32,
    pub backup_folder: Option<String>,
    pub backup_last_date: Option<String>,

    // Summary & Productivity: daily/weekly task goals
    pub daily_task_goal: u32,
    pub weekly_task_goal: u32,

    // Status bar (Zed-style info bar, Metis-specific)
    pub show_status_bar: bool,
    // Title bar across the top (Zed-style, Metis-specific). Always shown on
    // macOS, where it holds the traffic lights.
    pub show_title_bar: bool,

    // Notarize on Midnight (Metis-specific, docs/NOTARIZE.md). Off by default:
    // while it's off Metis makes no network calls.
    pub notarize: NotarizeSettings,

    // Remote Git TODO sync defaults (doc/GIT-SYNC.md). Off unless a Git source
    // is configured and enabled; default schedule is daily at 00:00 local time.
    pub git_sync: GitSyncSettings,
}

/// Global defaults for remote Git TODO sync (`doc/GIT-SYNC.md` §3).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GitSyncSettings {
    /// Default schedule inherited by sources with `schedule_kind = inherit`
    /// (default: daily at 00:00 local midnight with missed-window catch-up).
    pub default_schedule: crate::git_sync::schedule::SyncSchedule,
}

/// A Midnight network Metis can notarize on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MidnightNetwork {
    #[default]
    Preview,
    Preprod,
    /// A local devnet (development and tests).
    Undeployed,
}

impl MidnightNetwork {
    pub const ALL: [MidnightNetwork; 3] = [Self::Preview, Self::Preprod, Self::Undeployed];

    /// The network id the sidecar and proof files use.
    pub fn id(self) -> &'static str {
        match self {
            Self::Preview => "preview",
            Self::Preprod => "preprod",
            Self::Undeployed => "undeployed",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Preview => "Preview (test network)",
            Self::Preprod => "Preprod (test network)",
            Self::Undeployed => "Local devnet",
        }
    }
}

/// Which code sends notarizations (`docs/NOTARIZE.md` §4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NotaryBackend {
    /// In-process Rust (`src/native`): no Node, no proof server. The default
    /// in builds with the `native` feature.
    Native,
    /// The Node sidecar and a proof server (option A). A developer option:
    /// it's also the tool that deploys notary contracts.
    Sidecar,
}

impl NotaryBackend {
    /// The backend when neither the setting nor the variable chooses one.
    pub const BUILT_IN: NotaryBackend = if cfg!(feature = "native") {
        NotaryBackend::Native
    } else {
        NotaryBackend::Sidecar
    };

    pub fn id(self) -> &'static str {
        match self {
            Self::Native => "native",
            Self::Sidecar => "sidecar",
        }
    }
}

/// Per-network choices. Empty strings and `None` mean "the built-in default".
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NetworkSettings {
    /// Notary contract address (hex).
    pub contract_address: Option<String>,
    /// Habit stake contract address (hex, docs/HABITS.md §9.4).
    pub stake_contract: Option<String>,
    /// Node WebSocket RPC (`wss://…`).
    pub node_url: Option<String>,
    /// Indexer GraphQL over HTTP(S).
    pub indexer_url: Option<String>,
    /// Proof server base URL.
    pub proof_server_url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotarizeSettings {
    pub enabled: bool,
    #[serde(deserialize_with = "lenient_network")]
    pub network: MidnightNetwork,
    /// Keyed by [`MidnightNetwork::id`].
    pub networks: BTreeMap<String, NetworkSettings>,
    /// Blockfrost project token, needed for `preprod`.
    pub blockfrost_token: Option<String>,
    /// `None`: [`NotaryBackend::BUILT_IN`], unless `METIS_NOTARIZE_BACKEND`
    /// says otherwise. Not shown in the UI: a developer option.
    #[serde(
        deserialize_with = "lenient_backend",
        skip_serializing_if = "Option::is_none"
    )]
    pub backend: Option<NotaryBackend>,
    /// The `node` binary (default: `node` on `PATH`).
    pub node_path: Option<String>,
    /// The sidecar's `main.js` (default: next to the Metis binary, or the
    /// repository's `midnight/sidecar/dist` in development builds).
    pub sidecar_path: Option<String>,
}

impl Default for NotarizeSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            network: MidnightNetwork::Preview,
            networks: BTreeMap::new(),
            blockfrost_token: None,
            backend: None,
            node_path: None,
            sidecar_path: None,
        }
    }
}

impl NotarizeSettings {
    /// The choices for the selected network.
    pub fn current(&self) -> NetworkSettings {
        self.networks
            .get(self.network.id())
            .cloned()
            .unwrap_or_default()
    }

    /// Change the choices for the selected network.
    pub fn current_mut(&mut self) -> &mut NetworkSettings {
        self.networks
            .entry(self.network.id().to_string())
            .or_default()
    }
}

/// An unknown network name (a newer Metis, a typo) reads as the default
/// instead of making the whole settings file invalid.
fn lenient_network<'de, D: serde::Deserializer<'de>>(d: D) -> Result<MidnightNetwork, D::Error> {
    let name = String::deserialize(d)?;
    Ok(MidnightNetwork::ALL
        .into_iter()
        .find(|n| n.id() == name)
        .unwrap_or_default())
}

/// An unknown backend name reads as "not chosen".
fn lenient_backend<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<NotaryBackend>, D::Error> {
    let name = Option::<String>::deserialize(d)?;
    Ok(name.and_then(|n| match n.as_str() {
        "native" => Some(NotaryBackend::Native),
        "sidecar" => Some(NotaryBackend::Sidecar),
        _ => None,
    }))
}

/// `Some(trimmed)` for a non-empty value.
pub fn non_empty(v: Option<&str>) -> Option<&str> {
    v.map(str::trim).filter(|v| !v.is_empty())
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            home_view: "inbox".into(),
            projects_sort_by: ProjectsSortBy::Custom,
            projects_ordered: SortDirection::Descending,
            run_on_startup: false,
            run_in_background: false,
            clock_format: ClockFormat::H24,
            start_week: StartOfWeek::Monday,
            smart_date_recognition: true,
            complete_task: CompleteTask::Instantly,
            default_priority: 4,
            underline_completed_tasks: true,
            new_tasks_position: NewTaskPosition::End,
            always_show_completed_subtasks: false,
            task_complete_tone: true,
            open_task_sidebar: false,
            attention_at_one: true,
            enable_markdown_formatting: true,
            always_show_details_sidebar: false,
            spell_checking_enabled: true,
            automatic_reminders_enabled: true,
            automatic_reminders: 0,
            show_tasks_count: true,
            pane_position: 260.0,
            filters_list_view: false,
            views_order_visible: ["inbox", "today", "scheduled", "labels", "habits"]
                .into_iter()
                .map(String::from)
                .collect(),
            habits_view_added: true,
            habits_auto_seal: false,
            style_set: StyleSet::Mono,
            system_appearance: true,
            appearance: Appearance::Dark,
            use_system_accent: false,
            accent: "Blue".into(),
            font_scale: 1.0,
            calendar_enabled: false,
            quick_add_save_last_project: false,
            quick_add_keep_properties: false,
            quick_add_create_more: false,
            quick_add_last_project: None,
            backup_automatic: true,
            backup_max_count: 30,
            backup_folder: None,
            backup_last_date: None,
            daily_task_goal: 5,
            weekly_task_goal: 25,
            show_status_bar: true,
            notarize: NotarizeSettings::default(),
            git_sync: GitSyncSettings::default(),
            show_title_bar: true,
        }
    }
}

#[cfg(feature = "gpui")]
impl gpui::Global for Settings {}

impl Settings {
    pub fn config_dir() -> PathBuf {
        if let Some(dir) = crate::paths::config() {
            return dir;
        }
        std::env::var_os("METIS_CONFIG_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                dirs::config_dir()
                    .unwrap_or_else(|| PathBuf::from("."))
                    .join("metis")
            })
    }

    fn path() -> PathBuf {
        Self::config_dir().join("settings.json")
    }

    pub fn load() -> Self {
        let mut s: Settings = match std::fs::read_to_string(Self::path()) {
            Ok(text) => serde_json::from_str(&text).unwrap_or_else(|err| {
                log::warn!("settings.json is invalid ({err}); using defaults");
                Settings::default()
            }),
            Err(_) => Settings::default(),
        };
        s.add_habits_view_once();
        s
    }

    /// Show the Habits card once to people whose settings predate it. If
    /// they hide it later, it stays hidden.
    pub fn add_habits_view_once(&mut self) {
        if !self.habits_view_added {
            if !self.is_view_visible("habits") {
                self.views_order_visible.push("habits".into());
            }
            self.habits_view_added = true;
        }
    }

    pub fn save(&self) {
        let path = Self::path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        match serde_json::to_string_pretty(self) {
            Ok(json) => {
                // Write-then-rename so a crash never leaves a truncated file.
                let tmp = path.with_extension("json.tmp");
                if let Err(err) =
                    std::fs::write(&tmp, json).and_then(|_| std::fs::rename(&tmp, &path))
                {
                    log::error!("failed to save settings: {err}");
                }
            }
            Err(err) => log::error!("failed to serialise settings: {err}"),
        }
    }

    pub fn is_view_visible(&self, view: &str) -> bool {
        self.views_order_visible.iter().any(|v| v == view)
    }

    pub fn toggle_view(&mut self, view: &str) {
        if let Some(ix) = self.views_order_visible.iter().position(|v| v == view) {
            self.views_order_visible.remove(ix);
        } else {
            self.views_order_visible.push(view.to_string());
        }
    }

    /// Move a visible view one slot up (-1) or down (+1).
    pub fn move_view(&mut self, view: &str, delta: isize) {
        if let Some(ix) = self.views_order_visible.iter().position(|v| v == view) {
            let target = ix as isize + delta;
            if target >= 0 && (target as usize) < self.views_order_visible.len() {
                self.views_order_visible.swap(ix, target as usize);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn habits_card_is_added_once_to_older_settings() {
        // Settings written before Habits: no `habits_view_added` key.
        let mut old: Settings =
            serde_json::from_str(r#"{"views_order_visible": ["inbox", "today"]}"#).unwrap();
        assert!(!old.habits_view_added);
        old.add_habits_view_once();
        assert_eq!(old.views_order_visible, ["inbox", "today", "habits"]);
        // Hidden afterwards: stays hidden.
        old.toggle_view("habits");
        old.add_habits_view_once();
        assert!(!old.is_view_visible("habits"));
        // New installs have it from the start.
        let mut new = Settings::default();
        new.add_habits_view_once();
        assert_eq!(
            new.views_order_visible
                .iter()
                .filter(|v| *v == "habits")
                .count(),
            1
        );
    }

    #[test]
    fn notarize_is_off_by_default_and_old_files_still_load() {
        let s = Settings::default();
        assert!(!s.notarize.enabled);
        assert_eq!(s.notarize.network, MidnightNetwork::Preview);
        // A settings.json from before Notarize existed.
        let old: Settings = serde_json::from_str(r#"{"home_view":"today"}"#).unwrap();
        assert_eq!(old.home_view, "today");
        assert_eq!(old.notarize, NotarizeSettings::default());
        // Unknown fields inside the section are ignored, missing ones default.
        let partial: Settings = serde_json::from_str(
            r#"{"notarize":{"enabled":true,"network":"undeployed","future":1}}"#,
        )
        .unwrap();
        assert!(partial.notarize.enabled);
        assert_eq!(partial.notarize.network, MidnightNetwork::Undeployed);
        assert!(partial.notarize.networks.is_empty());
    }

    #[test]
    fn notarize_settings_round_trip_per_network() {
        let mut s = Settings::default();
        s.notarize.network = MidnightNetwork::Undeployed;
        s.notarize.current_mut().contract_address = Some("ab".repeat(32));
        s.notarize.current_mut().node_url = Some("ws://127.0.0.1:19944".into());
        s.notarize.blockfrost_token = Some("tok".into());
        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains(r#""network":"undeployed""#), "{json}");
        let back: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(back.notarize, s.notarize);
        assert_eq!(
            back.notarize.current().contract_address.as_deref(),
            Some("ab".repeat(32).as_str())
        );
        // Other networks keep their own (empty) choices.
        let mut preview = back.notarize.clone();
        preview.network = MidnightNetwork::Preview;
        assert_eq!(preview.current(), NetworkSettings::default());
    }

    #[test]
    fn an_unknown_network_reads_as_the_default() {
        let s: Settings = serde_json::from_str(
            r#"{"home_view":"today","notarize":{"enabled":true,"network":"mainnet"}}"#,
        )
        .unwrap();
        assert_eq!(s.notarize.network, MidnightNetwork::Preview);
        assert!(s.notarize.enabled);
        assert_eq!(s.home_view, "today");
        assert_eq!(non_empty(Some("  ")), None);
        assert_eq!(non_empty(Some(" x ")), Some("x"));
        assert_eq!(non_empty(None), None);

        let s: Settings = serde_json::from_str(r#"{"notarize":{"backend":"sidecar"}}"#).unwrap();
        assert_eq!(s.notarize.backend, Some(NotaryBackend::Sidecar));
        let s: Settings = serde_json::from_str(r#"{"notarize":{"backend":"warp"}}"#).unwrap();
        assert_eq!(s.notarize.backend, None);
        assert!(!serde_json::to_string(&s).unwrap().contains("backend"));
    }
}
