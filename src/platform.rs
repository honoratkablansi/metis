//! Platform-specific window chrome.
//!
//! - **macOS:** native menu bar and the system traffic lights, inset into the
//!   title bar (Zed's approach). Metis draws no window buttons and no ☰ menu.
//! - **Linux / Windows:** Metis draws the title bar, its window buttons and the
//!   ☰ application menu (see `title_bar.rs`).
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
        // Centred vertically in the 34px title bar (as in Zed).
        traffic_light_position: NATIVE_CHROME.then(|| point(px(9.), px(10.))),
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

/// Start moving the window with the mouse (title bar / header drag).
///
/// Windows: GPUI has no `start_window_move` there, so ask Windows for its
/// own move loop (which also gives Aero Snap). Posted, not sent, so the modal
/// loop runs after the current GPUI event handler has returned.
pub fn start_window_move(window: &gpui::Window) {
    #[cfg(windows)]
    win32::post_syscommand(window, win32::SC_DRAGMOVE);
    #[cfg(not(windows))]
    window.start_window_move();
}

/// Maximise, or restore when already maximised.
///
/// Windows: GPUI's `zoom_window` only ever maximises there.
pub fn toggle_maximize(window: &gpui::Window) {
    #[cfg(windows)]
    win32::toggle_maximize(window);
    #[cfg(not(windows))]
    window.zoom_window();
}

#[cfg(windows)]
mod win32 {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IsZoomed, PostMessageW, SW_MAXIMIZE, SW_RESTORE, ShowWindowAsync, WM_SYSCOMMAND,
    };

    /// `SC_MOVE | HTCAPTION`: move with the mouse, as if the caption was dragged.
    pub const SC_DRAGMOVE: usize = 0xF012;

    fn hwnd(window: &gpui::Window) -> Option<HWND> {
        // `Window::window_handle` (GPUI) shadows the raw-window-handle trait.
        match HasWindowHandle::window_handle(window).ok()?.as_raw() {
            RawWindowHandle::Win32(h) => Some(h.hwnd.get() as HWND),
            _ => None,
        }
    }

    pub fn post_syscommand(window: &gpui::Window, command: usize) {
        if let Some(hwnd) = hwnd(window) {
            // SAFETY: valid HWND of our own window; plain Win32 calls.
            unsafe {
                ReleaseCapture();
                PostMessageW(hwnd, WM_SYSCOMMAND, command, 0);
            }
        }
    }

    pub fn toggle_maximize(window: &gpui::Window) {
        if let Some(hwnd) = hwnd(window) {
            // SAFETY: valid HWND of our own window; plain Win32 calls.
            unsafe {
                let cmd = if IsZoomed(hwnd) != 0 {
                    SW_RESTORE
                } else {
                    SW_MAXIMIZE
                };
                ShowWindowAsync(hwnd, cmd);
            }
        }
    }
}
