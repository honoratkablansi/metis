//! Zed-style title bar: one flat strip across the whole window with the
//! application menu, the current view, Quick Find and the window controls.
//!
//! - **macOS:** the system traffic lights sit at the left; the menu lives in
//!   the native menu bar, so there is no ☰ button.
//! - **Linux:** small ghost buttons for minimise / maximise / close (Zed's
//!   Linux controls). Only shown when the compositor asks for client-side
//!   decorations.
//! - **Windows:** full-height caption buttons, close turns red on hover.
//!   Moving and maximise/restore go through Win32 (see `platform.rs`).
//!
//! It can be hidden in Preferences → Sidebar (not on macOS). The ☰ menu and
//! the window buttons then move into the content header.

use gpui::{
    AnyElement, Context, Decorations, FontWeight, Hsla, Pixels, Window, div, prelude::*, px, rgb,
};

use crate::platform::{NATIVE_CHROME, TRAFFIC_LIGHT_INSET};
use crate::settings::Settings;
use crate::sidebar::tooltip;
use crate::ui::{self, MenuItem, icon, theme};
use crate::workspace::{Modal, PrefPage, Workspace};

pub const TITLE_BAR_HEIGHT: Pixels = px(34.);

/// macOS always keeps it: the traffic lights live there.
pub fn visible(settings: &Settings) -> bool {
    NATIVE_CHROME || settings.show_title_bar
}

impl Workspace {
    pub fn render_title_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        let (title, _, _, emoji) = self.view_title_and_icon();
        let crumb = if emoji.is_empty() {
            title
        } else {
            format!("{emoji} {title}")
        };

        let left = div()
            .flex()
            .items_center()
            .gap(px(2.))
            .flex_shrink_0()
            .when(NATIVE_CHROME, |d| d.pl(TRAFFIC_LIGHT_INSET))
            .when(!NATIVE_CHROME, |d| {
                d.pl(px(6.)).child(self.app_menu_button(cx))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .pl(px(4.))
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.text)
                    .child(
                        // The small symbol (heavier wire, for sizes up to
                        // 32 px), reversed on dark themes as the logo
                        // guidelines ask. The SVG has 1/10 padding built in.
                        gpui::img(if t.is_dark {
                            "brand/metis-symbol-small-reversed.svg"
                        } else {
                            "brand/metis-symbol-small.svg"
                        })
                        .size(px(18.))
                        .flex_shrink_0(),
                    )
                    .child("Metis"),
            )
            .child(
                div()
                    .px(px(6.))
                    .text_sm()
                    .text_color(t.text_placeholder)
                    .child("/"),
            )
            .child(
                div()
                    .max_w(px(320.))
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .text_sm()
                    .text_color(t.text_muted)
                    .child(crumb),
            );

        let right = div()
            .flex()
            .items_center()
            .h_full()
            .flex_shrink_0()
            .gap(px(2.))
            .child(
                ui::icon_button("title-search", "search", cx)
                    .tooltip(|w, cx| tooltip("Quick Find  Ctrl+K", w, cx))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_modal(Modal::QuickFind, window, cx)
                    })),
            )
            .children(self.window_controls(window, cx))
            // Breathing room when the last element is a ghost button.
            .when(!cfg!(windows), |d| d.pr(px(6.)));

        div()
            .id("title-bar")
            .flex()
            .items_center()
            .w_full()
            .h(TITLE_BAR_HEIGHT)
            .flex_shrink_0()
            .bg(t.panel)
            .border_b_1()
            .border_color(t.border)
            .child(left)
            .child(Workspace::drag_region("title-drag"))
            .child(right)
            .into_any_element()
    }

    /// The ☰ button (Linux / Windows), in the title bar or, when that is
    /// hidden, in the content header.
    pub fn app_menu_button(&self, cx: &mut Context<Self>) -> AnyElement {
        ui::icon_button("app-menu", "menu", cx)
            .relative()
            .child(self.track_anchor("app-menu"))
            .tooltip(|w, cx| tooltip("Application Menu", w, cx))
            .on_click(cx.listener(|this, _, window, cx| {
                this.open_menu_below("app-menu", false, Self::app_menu_items(), window, cx);
            }))
            .into_any_element()
    }

    /// The ☰ menu (Linux / Windows). macOS shows the native menu bar instead.
    fn app_menu_items() -> Vec<MenuItem> {
        vec![
            MenuItem::entry("Quick Find", |this, window, cx| {
                this.open_modal(Modal::QuickFind, window, cx)
            })
            .shortcut("Ctrl+K"),
            MenuItem::entry("Preferences", |this, window, cx| {
                this.open_modal(Modal::Preferences(PrefPage::Main), window, cx)
            })
            .shortcut("Ctrl+,"),
            MenuItem::entry("Summary & Productivity", |this, window, cx| {
                this.open_modal(Modal::Productivity, window, cx)
            }),
            MenuItem::Separator,
            MenuItem::entry("Keyboard Shortcuts", |this, window, cx| {
                this.open_modal(Modal::Shortcuts, window, cx)
            })
            .shortcut("F1"),
            MenuItem::entry("About Metis", |this, window, cx| {
                this.open_modal(Modal::About, window, cx)
            }),
            MenuItem::Separator,
            MenuItem::entry("Quit", |_, _, cx| cx.quit()).shortcut("Ctrl+Q"),
        ]
    }

    /// Minimise / maximise / close, when Metis draws the window chrome.
    pub fn window_controls(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if NATIVE_CHROME {
            return None;
        }
        let maximized = window.is_maximized();
        let max_icon = if maximized { "copy" } else { "square" };

        if cfg!(windows) {
            // Windows hides its caption for us, so the buttons are always ours.
            let t = theme(cx).clone();
            let button = move |id: &'static str, name: &'static str, close: bool| {
                div()
                    .id(id)
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(46.))
                    .h_full()
                    .hover(move |s| {
                        if close && t.set == crate::theme::StyleSet::Mono {
                            s.bg(t.element_active)
                        } else if close {
                            s.bg(Hsla::from(rgb(0xc42b1c)))
                        } else {
                            s.bg(t.element_hover)
                        }
                    })
                    .child(icon(name, px(14.), t.text_muted))
            };
            return Some(
                div()
                    .flex()
                    .h_full()
                    .child(
                        button("win-min", "minus", false)
                            .on_click(|_, window, _| window.minimize_window()),
                    )
                    .child(
                        button("win-max", max_icon, false)
                            .on_click(|_, window, _| crate::platform::toggle_maximize(window)),
                    )
                    .child(
                        button("win-close", "x", true)
                            .on_click(|_, window, _| window.remove_window()),
                    )
                    .into_any_element(),
            );
        }

        if !matches!(window.window_decorations(), Decorations::Client { .. }) {
            return None;
        }
        let t = theme(cx).clone();
        let button = |id: &'static str, name: &'static str| {
            div()
                .id(id)
                .flex()
                .items_center()
                .justify_center()
                .size(px(24.))
                .rounded(px(6.))
                .cursor_pointer()
                .hover(|s| s.bg(t.element_hover))
                .active(|s| s.bg(t.element_active))
                .child(icon(name, px(14.), t.text_muted))
        };
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(4.))
                .pl(px(6.))
                .child(button("win-min", "minus").on_click(|_, window, _| window.minimize_window()))
                .child(
                    button("win-max", max_icon)
                        .on_click(|_, window, _| crate::platform::toggle_maximize(window)),
                )
                .child(button("win-close", "x").on_click(|_, window, _| window.remove_window()))
                .into_any_element(),
        )
    }
}
