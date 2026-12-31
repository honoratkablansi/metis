//! Metis — your light private project management system.
//!
//! A task manager with Zed's window chrome, built with GPUI and
//! gpui-component.

// Release builds on Windows are GUI apps: no console window behind Metis.
// `attach_parent_console` keeps CLI output working from a terminal.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

// Modules shared with the Android app live in crates/metis-core.
use metis_core::cli;
use metis_core::git_sync;
use metis_core::habit;
use metis_core::habit_seal;
use metis_core::habit_stake;
use metis_core::import;
use metis_core::notarize;
use metis_core::notary;
use metis_core::quick_parse;
use metis_core::seed;
use metis_core::settings;
use metis_core::store;
use metis_core::team;
#[cfg(feature = "native")]
use metis_core::native;
#[cfg(feature = "native")]
use metis_core::stake;
mod board;
mod content;
mod detail;
mod git_sync_ui;
mod habit_seal_ui;
mod habit_stake_ui;
mod habit_team_ui;
mod habits_ui;
mod notarize_ui;
mod platform;
mod preferences;
mod productivity;
mod sidebar;
mod status_bar;
mod team_ui;
mod theme;
mod title_bar;
mod ui;
mod update;
mod workspace;

use std::borrow::Cow;

use anyhow::Result;
use gpui::{
    App, AppContext, Application, AssetSource, Bounds, Focusable, SharedString, WindowBounds,
    WindowOptions, px, size,
};
use rust_embed::RustEmbed;

use crate::settings::Settings;
use crate::store::Store;
use crate::theme::Theme;
use crate::workspace::Workspace;

/// Lucide icons (ours and the ones gpui-component asks for), the isometric
/// icon sets, the logo marks the app shows, and fonts.
#[derive(RustEmbed)]
#[folder = "assets"]
#[include = "icons/*.svg"]
#[include = "brand/metis-symbol-small.svg"]
#[include = "brand/metis-symbol-small-reversed.svg"]
#[include = "brand/metis-app-icon.svg"]
#[include = "icons/iso/*/*.svg"]
#[include = "fonts/*.otf"]
struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(Self::get(path).map(|f| f.data))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(Self::iter()
            .filter(|p| p.starts_with(path))
            .map(|p| SharedString::from(p.to_string()))
            .collect())
    }
}

/// When started from a terminal on Windows, write to that terminal.
/// A GUI-subsystem process has no console of its own, so without this the
/// CLI commands and logs would print nothing. Fails quietly when launched
/// from Explorer or a shortcut.
#[cfg(windows)]
fn attach_parent_console() {
    use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    // SAFETY: plain Win32 call with a constant argument.
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

fn main() {
    #[cfg(windows)]
    attach_parent_console();

    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();

    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(code) = cli::run(&args) {
        std::process::exit(code);
    }

    let store = match Store::open_default() {
        Ok(store) => store,
        Err(err) => {
            eprintln!(
                "metis: cannot open database at {}: {err:#}",
                Store::db_path().display()
            );
            std::process::exit(1);
        }
    };

    Application::new()
        .with_assets(Assets)
        .run(move |cx: &mut App| {
            gpui_component::init(cx);

            // Bundle IBM Plex Sans (Zed's UI typeface) so weights render the same
            // everywhere, independent of the system's (often variable) fonts.
            let fonts: Vec<Cow<'static, [u8]>> = Assets::iter()
                .filter(|p| p.starts_with("fonts/") && p.ends_with(".otf"))
                .filter_map(|p| Assets::get(&p).map(|f| f.data))
                .collect();
            if let Err(err) = cx.text_system().add_fonts(fonts) {
                log::warn!("failed to load bundled fonts: {err:#}");
            }

            let settings = Settings::load();
            cx.set_global(Theme::from_settings(&settings, None));
            cx.set_global(settings);
            cx.bind_keys(workspace::bindings());
            platform::install_menus(cx);

            let bounds = Bounds::centered(None, size(px(1180.), px(760.)), cx);
            let window = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(platform::titlebar_options()),
                    window_decorations: platform::window_decorations(),
                    window_min_size: Some(size(px(360.), px(420.))),
                    app_id: Some("dev.metis.Metis".into()),
                    ..Default::default()
                },
                |window, cx| {
                    Theme::sync(window, cx);
                    let view = cx.new(|cx| Workspace::new(store, window, cx));
                    let handle = view.read(cx).focus_handle(cx);
                    window.focus(&handle);
                    cx.new(|cx| gpui_component::Root::new(view, window, cx))
                },
            );
            if let Err(err) = window {
                eprintln!("metis: failed to open window: {err:#}");
                cx.quit();
            }
            cx.on_window_closed(|cx| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            cx.activate(true);
        });
}
