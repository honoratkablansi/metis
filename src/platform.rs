//! Platform-specific window chrome.
//!
//! - **macOS:** native menu bar and the system traffic lights, inset into the
//!   sidebar header (Zed's approach). Metis draws no window buttons and no ☰ menu.
//! - **Linux / Windows:** client-side decorations; Metis draws round window
//!   buttons (Planify style) and offers the ☰ application menu.
//!
//! The menus are installed on every platform: macOS shows them in the menu
//! bar, the other platforms keep them for the key-binding hints.

use gpui::{
    App, Menu, MenuItem, Pixels, SystemMenuType, TitlebarOptions, WindowDecorations, point, px,
};

use crate::workspace::{
    About, NewProject, NewSection, NewTask, OpenInbox, OpenLabels, OpenPinboard, OpenPreferences,
    OpenProductivity, OpenScheduled, OpenToday, QuickFind, Quit, ShowShortcuts, ToggleBoard,
    ToggleSidebar,
};

/// True when the OS draws the menu bar and window buttons for us.
pub const NATIVE_CHROME: bool = cfg!(target_os = "macos");

/// Horizontal space reserved for the macOS traffic lights.
pub const TRAFFIC_LIGHT_INSET: Pixels = px(76.);

pub fn titlebar_options() -> TitlebarOptions {
    TitlebarOptions {
        title: Some("Metis".into()),
        appears_transparent: true,
        // Centred vertically in the 46px sidebar header.
        traffic_light_position: NATIVE_CHROME.then(|| point(px(14.), px(15.))),
    }
}

pub fn window_decorations() -> Option<WindowDecorations> {
    if NATIVE_CHROME {
        None
    } else {
        Some(WindowDecorations::Client)
    }
}

pub fn install_menus(cx: &mut App) {
    cx.set_menus(vec![
        Menu {
            name: "Metis".into(),
            items: vec![
                MenuItem::action("About Metis", About),
                MenuItem::separator(),
                MenuItem::action("Preferences…", OpenPreferences),
                MenuItem::separator(),
                MenuItem::os_submenu("Services", SystemMenuType::Services),
                MenuItem::separator(),
                MenuItem::action("Quit Metis", Quit),
            ],
        },
        Menu {
            name: "File".into(),
            items: vec![
                MenuItem::action("New Task", NewTask),
                MenuItem::action("New Project", NewProject),
                MenuItem::action("New Section", NewSection),
                MenuItem::separator(),
                MenuItem::action("Quick Find", QuickFind),
            ],
        },
        Menu {
            name: "View".into(),
            items: vec![
                MenuItem::action("Toggle Sidebar", ToggleSidebar),
                MenuItem::action("Toggle List / Board", ToggleBoard),
                MenuItem::separator(),
                MenuItem::action("Inbox", OpenInbox),
                MenuItem::action("Today", OpenToday),
                MenuItem::action("Scheduled", OpenScheduled),
                MenuItem::action("Labels", OpenLabels),
                MenuItem::action("Pinboard", OpenPinboard),
                MenuItem::separator(),
                MenuItem::action("Summary & Productivity", OpenProductivity),
            ],
        },
        Menu {
            name: "Help".into(),
            items: vec![MenuItem::action("Keyboard Shortcuts", ShowShortcuts)],
        },
    ]);
}
