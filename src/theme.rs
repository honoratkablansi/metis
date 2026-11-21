//! Colour themes and icon sets.
//!
//! A **style set** bundles a palette with an icon family. The three Midnight
//! sets take the brand hub's colours (Midnight Black `#0A0A0A`, White, Blue
//! `#0000FE`) and isometric icons in the projection of the Metis mark
//! (`assets/icons/iso`, made by `tools/iso_icons.py`):
//!
//! - **Midnight Mono** (default): black, greys and white; solid shaded icons.
//! - **Midnight Electric**: black and white with the brand blue; line icons.
//! - **Midnight Dusk**: blue-tinted night and day; two-tone icons.
//! - **Classic**: the original palettes on Zed's One Light / One Dark, the
//!   accent picker, and Lucide icons.
//!
//! Each set has a light and a dark variant, picked by the Appearance setting
//! (Light / Dark / Dark Blue; Dark Blue only differs from Dark in Classic).
//! Small UI glyphs (chevrons, close, plus, check) and any icon drawn under
//! 14 px stay Lucide in every set.

use std::sync::atomic::{AtomicU8, Ordering};

use gpui::{App, Global, Hsla, Rgba, Window, WindowAppearance, rgb, rgba};
use serde::{Deserialize, Serialize};

use crate::settings::Settings;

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

    fn id(self) -> u8 {
        match self {
            StyleSet::Mono => 0,
            StyleSet::Electric => 1,
            StyleSet::Dusk => 2,
            StyleSet::Classic => 3,
        }
    }

    fn from_id(id: u8) -> Self {
        match id {
            1 => StyleSet::Electric,
            2 => StyleSet::Dusk,
            3 => StyleSet::Classic,
            _ => StyleSet::Mono,
        }
    }
}

/// Icons drawn in every isometric set (`tools/iso_icons.py`). Other names
/// fall back to the Lucide icon in `assets/icons/`.
pub const ISO_ICONS: [&str; 41] = [
    "alarm-clock",
    "calendar",
    "calendar-clock",
    "calendar-days",
    "chart-column",
    "circle-check",
    "circle-check-big",
    "clock",
    "clock-fading",
    "cloud",
    "download",
    "file",
    "file-text",
    "file-up",
    "flag",
    "flame",
    "folder",
    "hard-drive-download",
    "hash",
    "history",
    "house",
    "inbox",
    "keyboard",
    "layout-grid",
    "lightbulb",
    "list",
    "list-checks",
    "monitor",
    "moon",
    "palette",
    "pin",
    "search",
    "settings",
    "shield-check",
    "square-kanban",
    "stamp",
    "star",
    "sun",
    "tag",
    "target",
    "trash-2",
];

/// Asset path of icon `name` in `set`.
pub fn icon_path(set: StyleSet, name: &str) -> String {
    match set.icon_dir() {
        Some(dir) if ISO_ICONS.contains(&name) => format!("icons/iso/{dir}/{name}.svg"),
        _ => format!("icons/{name}.svg"),
    }
}

/// The active set and whether it is dark, for helpers that have no `App`
/// at hand (`ui::icon`, `filter_color`). Written by `Theme::from_settings`.
static ACTIVE: AtomicU8 = AtomicU8::new(0x10);

fn set_active(set: StyleSet, dark: bool) {
    ACTIVE.store(set.id() | if dark { 0x10 } else { 0 }, Ordering::Relaxed);
}

pub fn active_set() -> StyleSet {
    StyleSet::from_id(ACTIVE.load(Ordering::Relaxed) & 0x0f)
}

fn active_dark() -> bool {
    ACTIVE.load(Ordering::Relaxed) & 0x10 != 0
}

/// Accent colours offered (the GNOME accent set).
pub const ACCENTS: [(&str, u32); 9] = [
    ("Blue", 0x3584e4),
    ("Teal", 0x2190a4),
    ("Green", 0x3a944a),
    ("Yellow", 0xc88800),
    ("Orange", 0xed5b00),
    ("Red", 0xe62d42),
    ("Pink", 0xd56199),
    ("Purple", 0x9141ac),
    ("Slate", 0x6f8396),
];

pub fn accent_hex(name: &str) -> u32 {
    ACCENTS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, c)| *c)
        .unwrap_or(ACCENTS[0].1)
}

#[derive(Clone, Debug)]
pub struct Theme {
    pub set: StyleSet,
    pub is_dark: bool,
    /// Main content background (Zed: editor.background).
    pub background: Hsla,
    /// Side panel / title bar / status bar (Zed: panel.background).
    pub panel: Hsla,
    /// Popovers, dialogs, inline task cards (Zed: elevated_surface).
    pub elevated: Hsla,
    pub border: Hsla,
    pub border_variant: Hsla,
    pub text: Hsla,
    pub text_muted: Hsla,
    pub text_placeholder: Hsla,
    pub element_hover: Hsla,
    pub element_active: Hsla,
    pub element_selected: Hsla,
    pub accent: Hsla,
    pub on_accent: Hsla,
    pub overlay: Hsla,
    pub danger: Hsla,
}

impl Global for Theme {}

fn c(hex: u32) -> Hsla {
    let rgba: Rgba = rgb(hex);
    rgba.into()
}

fn ca(hex: u32) -> Hsla {
    let rgba: Rgba = rgba(hex);
    rgba.into()
}

/// Neutrals and accent of a Midnight set variant.
struct Palette {
    background: u32,
    panel: u32,
    elevated: u32,
    border: u32,
    border_variant: u32,
    text: u32,
    text_muted: u32,
    text_placeholder: u32,
    /// Hover/active tints: (rgb of the tint, hover alpha, active alpha).
    tint: (u32, u8, u8),
    accent: u32,
    /// Alpha of `accent` behind selected rows.
    selected: f32,
    on_accent: u32,
    overlay: u32,
    danger: u32,
}

const MIDNIGHT_BLACK: u32 = 0x0a0a0a;
const MIDNIGHT_BLUE: u32 = 0x0000fe;

const MONO_DARK: Palette = Palette {
    background: MIDNIGHT_BLACK,
    panel: 0x111111,
    elevated: 0x1c1c1c,
    border: 0x2e2e2e,
    border_variant: 0x1f1f1f,
    text: 0xf2f2f2,
    text_muted: 0xa3a3a3,
    text_placeholder: 0x636363,
    tint: (0xffffff, 0x0f, 0x1a),
    accent: 0xf2f2f2,
    selected: 0.12,
    on_accent: MIDNIGHT_BLACK,
    overlay: 0x0000_0099,
    // Mono has no hues: overdue/danger is the strongest grey, set apart by
    // its tinted background.
    danger: 0xffffff,
};

const MONO_LIGHT: Palette = Palette {
    background: 0xffffff,
    panel: 0xf4f4f4,
    elevated: 0xffffff,
    border: 0xdcdcdc,
    border_variant: 0xebebeb,
    text: MIDNIGHT_BLACK,
    text_muted: 0x5e5e5e,
    text_placeholder: 0x9e9e9e,
    tint: (0x000000, 0x0d, 0x1a),
    accent: MIDNIGHT_BLACK,
    selected: 0.08,
    on_accent: 0xffffff,
    overlay: 0x0000_0033,
    danger: 0x000000,
};

/// Electric keeps Mono's neutrals. On black the brand blue is too dark to
/// read (2.3:1), so the dark variant lifts it to `#5252FF`.
const ELECTRIC_DARK: Palette = Palette {
    accent: 0x5252ff,
    selected: 0.26,
    on_accent: 0xffffff,
    danger: 0xff6b6b,
    ..MONO_DARK
};

const ELECTRIC_LIGHT: Palette = Palette {
    accent: MIDNIGHT_BLUE,
    selected: 0.10,
    on_accent: 0xffffff,
    danger: 0xd92d20,
    ..MONO_LIGHT
};

const DUSK_DARK: Palette = Palette {
    background: 0x0c0c22,
    panel: 0x08081a,
    elevated: 0x15153a,
    border: 0x2a2a5a,
    border_variant: 0x1c1c44,
    text: 0xe8e8ff,
    text_muted: 0xa0a0d0,
    text_placeholder: 0x62629a,
    tint: (0xc8c8ff, 0x10, 0x1c),
    accent: 0x8080ff,
    selected: 0.22,
    on_accent: 0x0a0a2a,
    overlay: 0x0000_0099,
    danger: 0xff7a8a,
};

const DUSK_LIGHT: Palette = Palette {
    background: 0xf6f6ff,
    panel: 0xececfb,
    elevated: 0xffffff,
    border: 0xd4d4f0,
    border_variant: 0xe3e3f7,
    text: 0x0c0c2e,
    text_muted: 0x55557e,
    text_placeholder: 0x9a9ac0,
    tint: (0x0c0c66, 0x0d, 0x1a),
    accent: MIDNIGHT_BLUE,
    selected: 0.12,
    on_accent: 0xffffff,
    overlay: 0x0c0c_2e33,
    danger: 0xd92d40,
};

impl Theme {
    /// Theme for a set and appearance. `accent` is only used by Classic.
    pub fn new(set: StyleSet, appearance: Appearance, accent: u32) -> Self {
        let dark = appearance != Appearance::Light;
        let palette = match (set, dark) {
            (StyleSet::Classic, _) => return Theme::classic(appearance, accent),
            (StyleSet::Mono, true) => &MONO_DARK,
            (StyleSet::Mono, false) => &MONO_LIGHT,
            (StyleSet::Electric, true) => &ELECTRIC_DARK,
            (StyleSet::Electric, false) => &ELECTRIC_LIGHT,
            (StyleSet::Dusk, true) => &DUSK_DARK,
            (StyleSet::Dusk, false) => &DUSK_LIGHT,
        };
        let p = palette;
        let (tint, hover, active) = p.tint;
        let accent = c(p.accent);
        Theme {
            set,
            is_dark: dark,
            background: c(p.background),
            panel: c(p.panel),
            elevated: c(p.elevated),
            border: c(p.border),
            border_variant: c(p.border_variant),
            text: c(p.text),
            text_muted: c(p.text_muted),
            text_placeholder: c(p.text_placeholder),
            element_hover: ca(tint << 8 | hover as u32),
            element_active: ca(tint << 8 | active as u32),
            element_selected: accent.opacity(p.selected),
            accent,
            on_accent: c(p.on_accent),
            overlay: ca(p.overlay),
            danger: c(p.danger),
        }
    }

    fn classic(appearance: Appearance, accent: u32) -> Self {
        let accent = c(accent);
        match appearance {
            Appearance::Light => Theme {
                set: StyleSet::Classic,
                is_dark: false,
                background: c(0xfafafa),
                panel: c(0xf0f0f1),
                elevated: c(0xffffff),
                border: c(0xd9d9db),
                border_variant: c(0xe6e6e8),
                text: c(0x2f3137),
                text_muted: c(0x6b6e78),
                text_placeholder: c(0xa0a1a7),
                element_hover: ca(0x0000000d),
                element_active: ca(0x0000001a),
                element_selected: accent.opacity(0.14),
                accent,
                on_accent: c(0xffffff),
                overlay: ca(0x00000033),
                danger: c(0xe62d42),
            },
            Appearance::Dark => Theme {
                set: StyleSet::Classic,
                is_dark: true,
                background: c(0x282c33),
                panel: c(0x2f343e),
                elevated: c(0x323843),
                border: c(0x464b57),
                border_variant: c(0x363c46),
                text: c(0xdce0e5),
                text_muted: c(0xa9afbc),
                text_placeholder: c(0x6f7582),
                element_hover: ca(0xffffff0f),
                element_active: ca(0xffffff1a),
                element_selected: accent.opacity(0.22),
                accent,
                on_accent: c(0xffffff),
                overlay: ca(0x00000066),
                danger: c(0xff6b6b),
            },
            Appearance::DarkBlue => Theme {
                set: StyleSet::Classic,
                is_dark: true,
                background: c(0x1a2130),
                panel: c(0x151b28),
                elevated: c(0x222b3d),
                border: c(0x2e3a52),
                border_variant: c(0x263046),
                text: c(0xd6deeb),
                text_muted: c(0x8d9bb5),
                text_placeholder: c(0x5b6782),
                element_hover: ca(0xffffff0f),
                element_active: ca(0xffffff1a),
                element_selected: accent.opacity(0.24),
                accent,
                on_accent: c(0xffffff),
                overlay: ca(0x00000077),
                danger: c(0xff6b6b),
            },
        }
    }

    /// Resolve the effective theme from settings (and the OS appearance if
    /// "Use System Settings" is on).
    pub fn from_settings(settings: &Settings, window_appearance: Option<WindowAppearance>) -> Self {
        let appearance = if settings.system_appearance {
            match window_appearance {
                Some(WindowAppearance::Light | WindowAppearance::VibrantLight) => Appearance::Light,
                Some(WindowAppearance::Dark | WindowAppearance::VibrantDark) => {
                    if settings.appearance == Appearance::DarkBlue {
                        Appearance::DarkBlue
                    } else {
                        Appearance::Dark
                    }
                }
                None => settings.appearance,
            }
        } else {
            settings.appearance
        };
        let theme = Theme::new(settings.style_set, appearance, accent_hex(&settings.accent));
        set_active(theme.set, theme.is_dark);
        theme
    }

    /// Re-derive the global theme and rem size from the current settings.
    pub fn sync(window: &mut Window, cx: &mut App) {
        let settings = cx.global::<Settings>().clone();
        let theme = Theme::from_settings(&settings, Some(window.appearance()));
        theme.apply_to_components(cx);
        cx.set_global(theme);
        window.set_rem_size(gpui::px(16.0 * settings.font_scale as f32));
        window.refresh();
    }

    /// Make gpui-component widgets (inputs, date picker, switches, buttons,
    /// charts) use the Metis palette and accent.
    fn apply_to_components(&self, cx: &mut App) {
        use gpui_component::{Theme as CTheme, ThemeMode};
        CTheme::change(
            if self.is_dark {
                ThemeMode::Dark
            } else {
                ThemeMode::Light
            },
            None,
            cx,
        );
        let c = CTheme::global_mut(cx);
        c.font_family = crate::workspace::UI_FONT.into();
        c.radius = gpui::px(6.);
        c.background = self.background;
        c.foreground = self.text;
        c.border = self.border;
        c.input = self.border;
        c.ring = self.accent;
        c.caret = self.accent;
        c.selection = self.accent.opacity(0.3);
        c.popover = self.elevated;
        c.popover_foreground = self.text;
        c.muted = self.panel;
        c.muted_foreground = self.text_muted;
        c.accent = self.element_hover;
        c.accent_foreground = self.text;
        c.primary = self.accent;
        c.primary_hover = self.accent.opacity(0.9);
        c.primary_active = self.accent.opacity(0.8);
        c.primary_foreground = self.on_accent;
        c.secondary = self.element_hover;
        c.secondary_hover = self.element_active;
        c.secondary_active = self.element_active;
        c.secondary_foreground = self.text;
        c.danger = self.danger;
        c.switch = self.element_active;
        c.list_hover = self.element_hover;
        c.list_active = self.element_selected;
        c.progress_bar = self.accent;
        c.slider_bar = self.accent;
        c.chart_1 = self.accent;
        c.chart_2 = self.accent.opacity(0.55);
        c.overlay = self.overlay;
        if self.set == StyleSet::Mono {
            // gpui-component's own status colours, greyed like the rest.
            let strong = self.text;
            let mid = self.text_muted;
            c.success = strong;
            c.warning = strong;
            c.info = strong;
            c.success_hover = strong.opacity(0.9);
            c.success_active = strong.opacity(0.8);
            c.warning_hover = strong.opacity(0.9);
            c.warning_active = strong.opacity(0.8);
            c.success_foreground = self.background;
            c.warning_foreground = self.background;
            c.red = mid;
            c.green = mid;
            c.blue = mid;
            c.yellow = mid;
            c.magenta = mid;
            c.cyan = mid;
            let light = mid.opacity(0.5);
            c.red_light = light;
            c.green_light = light;
            c.blue_light = light;
            c.yellow_light = light;
            c.magenta_light = light;
            c.cyan_light = light;
        }
    }

    /// Colour for a priority checkbox ring.
    pub fn priority_color(&self, priority: u8) -> Hsla {
        if self.set == StyleSet::Mono {
            // Higher priority = stronger grey.
            let (p1, p2, p3) = if self.is_dark {
                (0xffffff, 0xbdbdbd, 0x8a8a8a)
            } else {
                (0x000000, 0x4d4d4d, 0x8c8c8c)
            };
            return match priority {
                1 => c(p1),
                2 => c(p2),
                3 => c(p3),
                _ => self.text_muted.opacity(0.7),
            };
        }
        match priority {
            1 => c(0xff7066),
            2 => c(0xff9a14),
            3 => c(0x5297ff),
            _ => self.text_muted.opacity(0.7),
        }
    }
}

/// Colour of the Notarized mark on list rows and board cards. No view,
/// project or label colour uses it, so notarized tasks stand out.
pub fn notarized_color() -> Hsla {
    let dark = active_dark();
    c(match active_set() {
        StyleSet::Classic => 0x6c5ce7,
        StyleSet::Mono => mono(dark),
        StyleSet::Electric => electric(dark),
        StyleSet::Dusk if dark => 0xc8b6ff,
        StyleSet::Dusk => 0x5a2bd6,
    })
}

fn mono(dark: bool) -> u32 {
    if dark {
        MONO_DARK.text
    } else {
        MONO_LIGHT.text
    }
}

fn electric(dark: bool) -> u32 {
    if dark {
        ELECTRIC_DARK.accent
    } else {
        ELECTRIC_LIGHT.accent
    }
}

/// Colours of the sidebar filter cards (and the "due today" colour) in the
/// active set.
pub fn filter_color(view: &str) -> Hsla {
    filter_color_for(active_set(), active_dark(), view)
}

/// Filter colour of `view` in a given set, for previews.
pub fn filter_color_for(set: StyleSet, dark: bool, view: &str) -> Hsla {
    c(match set {
        StyleSet::Classic => match view {
            "inbox" => 0x3584e4,
            "today" => 0x33b864,
            "scheduled" => 0x9141ac,
            "labels" => 0x986a44,
            "pinboard" => 0xe01b24,
            "completed" => 0xed5b00,
            "tomorrow" => 0x2190a4,
            "anytime" => 0x6f8396,
            "unlabeled" => 0x77767b,
            "all-items" => 0x1c71d8,
            "habits" => 0x26a269,
            _ => 0x3584e4,
        },
        StyleSet::Mono => mono(dark),
        StyleSet::Electric => electric(dark),
        // A ramp of blues and violets around the brand blue.
        StyleSet::Dusk => {
            let (d, l) = match view {
                "today" => (0x7cc4ff, 0x0067c7),
                "scheduled" => (0xb08cff, 0x6b2ee6),
                "labels" => (0x9fa6d9, 0x4a5199),
                "pinboard" => (0xe08cff, 0x9b1fd1),
                "completed" => (0x7fb0ff, 0x2a5bd7),
                "tomorrow" => (0x9fd8ff, 0x0a7bb5),
                "anytime" => (0xa0a0d0, 0x55557e),
                "unlabeled" => (0x8a8ab0, 0x6a6a90),
                "all-items" => (0x8f9bff, 0x2b3ae0),
                "habits" => (0x8cc8ff, 0x1f5fd1),
                _ => (0x8080ff, MIDNIGHT_BLUE),
            };
            if dark { d } else { l }
        }
    })
}

/// Colours offered for projects and labels.
pub const ITEM_COLORS: [(&str, u32); 10] = [
    ("berry_red", 0xb8255f),
    ("red", 0xdb4035),
    ("orange", 0xff9933),
    ("yellow", 0xfad000),
    ("green", 0x7ecc49),
    ("teal", 0x158fad),
    ("sky_blue", 0x14aaf5),
    ("blue", 0x4073ff),
    ("grape", 0x884dff),
    ("charcoal", 0x808080),
];

pub fn item_color(name: &str) -> Hsla {
    let hex = ITEM_COLORS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, h)| *h)
        .unwrap_or(0x808080);
    if active_set() == StyleSet::Mono {
        c(grey_of(hex, active_dark()))
    } else {
        c(hex)
    }
}

/// Mono stand-in for a project/label colour: a grey that keeps the
/// colour's lightness order (so different colours stay different), squeezed
/// into a range that reads on the Mono background.
fn grey_of(hex: u32, dark: bool) -> u32 {
    let channel = |shift: u32| {
        let v = ((hex >> shift) & 0xff) as f32 / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let luma = 0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0);
    let lightness = luma.powf(1.0 / 2.2); // back to a perceptual 0..1
    let (lo, hi) = if dark { (0x80, 0xe6) } else { (0x26, 0x8c) };
    let g = (lo as f32 + lightness * (hi - lo) as f32).round() as u32;
    g << 16 | g << 8 | g
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_iso_icon_exists_in_every_set() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets");
        for set in StyleSet::ALL {
            for name in ISO_ICONS {
                let path = root.join(icon_path(set, name));
                assert!(path.is_file(), "missing {}", path.display());
            }
        }
    }

    #[test]
    fn iso_folders_hold_only_listed_icons() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/icons/iso");
        for set in StyleSet::ALL {
            let Some(dir) = set.icon_dir() else { continue };
            for entry in std::fs::read_dir(root.join(dir)).unwrap() {
                let name = entry.unwrap().file_name().into_string().unwrap();
                let stem = name.trim_end_matches(".svg");
                assert!(
                    ISO_ICONS.contains(&stem),
                    "{dir}/{name} is not in ISO_ICONS"
                );
            }
        }
    }

    #[test]
    fn non_iso_names_fall_back_to_lucide() {
        assert_eq!(icon_path(StyleSet::Mono, "x"), "icons/x.svg");
        assert_eq!(icon_path(StyleSet::Classic, "inbox"), "icons/inbox.svg");
        assert_eq!(
            icon_path(StyleSet::Dusk, "inbox"),
            "icons/iso/duo/inbox.svg"
        );
    }

    #[test]
    fn mono_is_greyscale() {
        for appearance in Appearance::ALL {
            let t = Theme::new(StyleSet::Mono, appearance, 0x3584e4);
            let mut colours = vec![
                t.background,
                t.panel,
                t.elevated,
                t.border,
                t.text,
                t.text_muted,
                t.accent,
                t.danger,
            ];
            colours.extend((1..=4).map(|p| t.priority_color(p)));
            colours.extend(
                ITEM_COLORS
                    .iter()
                    .map(|(_, hex)| c(grey_of(*hex, t.is_dark))),
            );
            for colour in colours {
                assert!(colour.s < 0.01, "{colour:?} is not grey");
            }
        }
    }

    #[test]
    fn mono_greys_keep_project_colours_apart() {
        for dark in [false, true] {
            let mut greys: Vec<u32> = ITEM_COLORS.iter().map(|(_, h)| grey_of(*h, dark)).collect();
            greys.sort();
            greys.dedup();
            assert!(greys.len() >= 6, "too few distinct greys: {greys:x?}");
        }
    }

    #[test]
    fn midnight_sets_ignore_the_accent_picker() {
        for set in [StyleSet::Mono, StyleSet::Electric, StyleSet::Dusk] {
            let a = Theme::new(set, Appearance::Dark, 0x3584e4);
            let b = Theme::new(set, Appearance::Dark, 0xe62d42);
            assert_eq!(a.accent, b.accent);
        }
        let a = Theme::new(StyleSet::Classic, Appearance::Dark, 0x3584e4);
        let b = Theme::new(StyleSet::Classic, Appearance::Dark, 0xe62d42);
        assert_ne!(a.accent, b.accent);
    }

    #[test]
    fn dark_blue_is_dark_in_midnight_sets() {
        let t = Theme::new(StyleSet::Electric, Appearance::DarkBlue, 0);
        assert!(t.is_dark);
        assert_eq!(
            t.background,
            Theme::new(StyleSet::Electric, Appearance::Dark, 0).background
        );
    }
}
