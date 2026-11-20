//! Colour themes.
//!
//! Planify offers three styles (Light, Dark, Dark Blue) and a selectable accent
//! colour. Metis keeps those choices but builds the palettes on Zed's
//! One Light / One Dark so the chrome reads like Zed: flat surfaces, 1px
//! borders, and muted secondary text.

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

/// Accent colours offered by Planify (the GNOME accent set).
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

impl Theme {
    pub fn new(appearance: Appearance, accent: u32) -> Self {
        let accent = c(accent);
        match appearance {
            Appearance::Light => Theme {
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
        Theme::new(appearance, accent_hex(&settings.accent))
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
    }

    /// Colour for a priority checkbox ring (Planify convention).
    pub fn priority_color(&self, priority: u8) -> Hsla {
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
    c(0x6c5ce7)
}

/// Colours of the sidebar filter cards (Planify's palette).
pub fn filter_color(view: &str) -> Hsla {
    c(match view {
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
        _ => 0x3584e4,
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
    c(ITEM_COLORS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, h)| *h)
        .unwrap_or(0x808080))
}
