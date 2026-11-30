//! The appearance choices stored in settings: light/dark and the style set.
//! The colours themselves live with each UI (the desktop's `theme.rs`, the
//! Android app's `Theme.kt`).

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Appearance {
    Light,
    #[default]
    Dark,
    DarkBlue,
}

impl Appearance {
    pub const ALL: [Appearance; 3] = [Appearance::Light, Appearance::Dark, Appearance::DarkBlue];

    pub fn label(self) -> &'static str {
        match self {
            Appearance::Light => "Light Style",
            Appearance::Dark => "Dark Style",
            Appearance::DarkBlue => "Dark Blue Style",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Appearance::Light => "Clean light theme",
            Appearance::Dark => "Elegant dark theme",
            Appearance::DarkBlue => "Professional blue theme",
        }
    }

    pub fn short(self) -> &'static str {
        match self {
            Appearance::Light => "Light",
            Appearance::Dark => "Dark",
            Appearance::DarkBlue => "Dark Blue",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum StyleSet {
    #[default]
    Mono,
    Electric,
    Dusk,
    Classic,
}

impl StyleSet {
    pub const ALL: [StyleSet; 4] = [
        StyleSet::Mono,
        StyleSet::Electric,
        StyleSet::Dusk,
        StyleSet::Classic,
    ];

    pub fn label(self) -> &'static str {
        match self {
            StyleSet::Mono => "Midnight Mono",
            StyleSet::Electric => "Midnight Electric",
            StyleSet::Dusk => "Midnight Dusk",
            StyleSet::Classic => "Classic",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            StyleSet::Mono => "Black, grey and white · solid icons",
            StyleSet::Electric => "Black, white and Midnight blue · line icons",
            StyleSet::Dusk => "Blue-tinted night and day · two-tone icons",
            StyleSet::Classic => "Zed palettes, accent picker, Lucide icons",
        }
    }

    /// Folder under `assets/icons/iso/` with this set's icons.
    pub fn icon_dir(self) -> Option<&'static str> {
        match self {
            StyleSet::Mono => Some("solid"),
            StyleSet::Electric => Some("line"),
            StyleSet::Dusk => Some("duo"),
            StyleSet::Classic => None,
        }
    }

    /// Whether the user's accent colour applies (the Midnight sets bring
    /// their own).
    pub fn uses_accent(self) -> bool {
        self == StyleSet::Classic
    }

    pub fn id(self) -> u8 {
        match self {
            StyleSet::Mono => 0,
            StyleSet::Electric => 1,
            StyleSet::Dusk => 2,
            StyleSet::Classic => 3,
        }
    }

    pub fn from_id(id: u8) -> Self {
        match id {
            1 => StyleSet::Electric,
            2 => StyleSet::Dusk,
            3 => StyleSet::Classic,
            _ => StyleSet::Mono,
        }
    }
}
