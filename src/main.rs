//! Metis — your light private project management system.
//!
//! Planify's layout and feature set, Zed's window chrome, built with GPUI.

mod content;
mod preferences;
mod quick_parse;
mod settings;
mod sidebar;
mod status_bar;
mod store;
mod text_input;
mod theme;
mod ui;
mod workspace;

use std::borrow::Cow;

use anyhow::Result;
use gpui::{
    App, AppContext, Application, AssetSource, Bounds, SharedString, TitlebarOptions, WindowBounds,
    WindowDecorations, WindowOptions, px, size,
};
use rust_embed::RustEmbed;

use crate::settings::Settings;
use crate::store::Store;
use crate::theme::Theme;
use crate::workspace::Workspace;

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
            cx.bind_keys(text_input::bindings());
            cx.bind_keys(workspace::bindings());

            let bounds = Bounds::centered(None, size(px(1180.), px(760.)), cx);
            let window = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Metis".into()),
                        appears_transparent: true,
                        traffic_light_position: None,
                    }),
                    window_decorations: Some(WindowDecorations::Client),
                    window_min_size: Some(size(px(640.), px(420.))),
                    app_id: Some("dev.metis.Metis".into()),
                    ..Default::default()
                },
                |window, cx| {
                    Theme::sync(window, cx);
                    let view = cx.new(|cx| Workspace::new(store, window, cx));
                    let handle = gpui::Focusable::focus_handle(view.read(cx), cx);
                    window.focus(&handle);
                    view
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
