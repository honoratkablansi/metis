//! Metis — your light private project management system.
//!
//! Planify's layout and feature set, Zed's window chrome, built with GPUI and
//! gpui-component.

mod board;
mod cli;
mod content;
mod detail;
mod import;
mod platform;
mod preferences;
mod productivity;
mod quick_parse;
mod settings;
mod sidebar;
mod status_bar;
mod store;
mod theme;
mod ui;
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

/// Lucide icons (ours and the ones gpui-component asks for) plus fonts.
#[derive(RustEmbed)]
#[folder = "assets"]
#[include = "icons/*.svg"]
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

fn main() {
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
                    window_min_size: Some(size(px(640.), px(420.))),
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
