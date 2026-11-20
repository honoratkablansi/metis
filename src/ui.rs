//! Small component helpers in the spirit of Zed's `ui` crate.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Div, ElementId, FontWeight, Hsla, IntoElement, Pixels, Point, SharedString,
    Stateful, Svg, Window, div, prelude::*, px, svg,
};

use crate::theme::Theme;
use crate::workspace::Workspace;

pub fn theme(cx: &App) -> &Theme {
    cx.global::<Theme>()
}

/// Smallest size at which isometric icons are drawn.
const ISO_MIN_SIZE: Pixels = px(14.);

/// Icon `name` in the active style set (isometric where the set has one,
/// Lucide otherwise).
pub fn icon(name: &str, size: Pixels, color: Hsla) -> Svg {
    icon_in(crate::theme::active_set(), name, size, color)
}

/// Icon `name` as drawn in `set` (for previews of other sets). Below
/// `ISO_MIN_SIZE` an isometric icon turns to mush, so the Lucide glyph is used.
pub fn icon_in(set: crate::theme::StyleSet, name: &str, size: Pixels, color: Hsla) -> Svg {
    let set = if size < ISO_MIN_SIZE {
        crate::theme::StyleSet::Classic
    } else {
        set
    };
    svg()
        .path(SharedString::from(crate::theme::icon_path(set, name)))
        .size(size)
        .flex_shrink_0()
        .text_color(color)
}

/// Square, borderless icon button (Zed `IconButton`).
pub fn icon_button(id: impl Into<ElementId>, name: &str, cx: &App) -> Stateful<Div> {
    let t = theme(cx);
    div()
        .id(id.into())
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .size(px(28.))
        .rounded(px(6.))
        .cursor_pointer()
        .hover(|s| s.bg(t.element_hover))
        .active(|s| s.bg(t.element_active))
        .child(icon(name, px(16.), t.text_muted))
}

/// gpui-component `Switch`. The surrounding row handles the click.
pub fn switch(id: impl Into<ElementId>, on: bool, _cx: &App) -> gpui_component::switch::Switch {
    gpui_component::switch::Switch::new(id).checked(on)
}

/// Radio indicator.
pub fn radio(on: bool, cx: &App) -> Div {
    let t = theme(cx);
    div()
        .flex_shrink_0()
        .size(px(18.))
        .rounded_full()
        .border_2()
        .border_color(if on { t.accent } else { t.border })
        .flex()
        .items_center()
        .justify_center()
        .when(on, |d| {
            d.child(div().size(px(8.)).rounded_full().bg(t.accent))
        })
}

/// Check box indicator (square).
pub fn checkbox(on: bool, cx: &App) -> Div {
    let t = theme(cx);
    div()
        .flex_shrink_0()
        .size(px(18.))
        .rounded(px(4.))
        .border_2()
        .border_color(if on { t.accent } else { t.border })
        .when(on, |d| d.bg(t.accent))
        .flex()
        .items_center()
        .justify_center()
        .when(on, |d| d.child(icon("check", px(12.), t.on_accent)))
}

/// Title + optional subtitle stacked, as in an `AdwActionRow`.
pub fn row_text(title: impl Into<SharedString>, subtitle: Option<SharedString>, cx: &App) -> Div {
    let t = theme(cx);
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap(px(2.))
        .child(div().text_sm().text_color(t.text).child(title.into()))
        .when_some(subtitle, |d, s| {
            d.child(div().text_xs().text_color(t.text_muted).child(s))
        })
}

/// A preference row: [prefix] title/subtitle ... suffix.
pub fn pref_row(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    subtitle: Option<&str>,
    suffix: impl IntoElement,
    cx: &App,
) -> Stateful<Div> {
    div()
        .id(id.into())
        .flex()
        .items_center()
        .gap(px(12.))
        .min_h(px(48.))
        .px(px(12.))
        .py(px(8.))
        .child(row_text(
            title,
            subtitle.map(|s| SharedString::from(s.to_string())),
            cx,
        ))
        .child(suffix)
}

/// A boxed group of rows with an optional heading (`AdwPreferencesGroup`).
pub fn group(title: Option<&str>, rows: Vec<AnyElement>, cx: &App) -> Div {
    let t = theme(cx);
    let count = rows.len();
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .when_some(title, |d, title| {
            d.child(
                div()
                    .px(px(4.))
                    .text_sm()
                    .font_weight(FontWeight::BOLD)
                    .text_color(t.text)
                    .child(title.to_string()),
            )
        })
        .child(
            div()
                .flex()
                .flex_col()
                .rounded(px(10.))
                .border_1()
                .border_color(t.border_variant)
                .bg(t.elevated)
                .overflow_hidden()
                .children(rows.into_iter().enumerate().map(move |(ix, row)| {
                    div()
                        .when(ix + 1 < count, |d| {
                            d.border_b_1().border_color(t.border_variant)
                        })
                        .child(row)
                })),
        )
}

/// Value shown at the end of a combo row: "Value ⌄".
pub fn combo_value(value: impl Into<SharedString>, cx: &App) -> Div {
    let t = theme(cx);
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .text_sm()
        .text_color(t.text_muted)
        .child(value.into())
        .child(icon("chevron-down", px(14.), t.text_muted))
}

/// "− value +" stepper (`AdwSpinRow`).
pub fn stepper(
    id: &str,
    value: impl Into<SharedString>,
    on_dec: impl Fn(&mut Workspace, &mut Window, &mut gpui::Context<Workspace>) + 'static,
    on_inc: impl Fn(&mut Workspace, &mut Window, &mut gpui::Context<Workspace>) + 'static,
    cx: &mut gpui::Context<Workspace>,
) -> Div {
    let t = theme(cx).clone();
    div()
        .flex()
        .items_center()
        .gap(px(4.))
        .child(
            icon_button(SharedString::from(format!("{id}-dec")), "minus", cx)
                .on_click(cx.listener(move |w, _, win, cx| on_dec(w, win, cx))),
        )
        .child(
            div()
                .min_w(px(52.))
                .flex()
                .justify_center()
                .text_sm()
                .text_color(t.text)
                .child(value.into()),
        )
        .child(
            icon_button(SharedString::from(format!("{id}-inc")), "plus", cx)
                .on_click(cx.listener(move |w, _, win, cx| on_inc(w, win, cx))),
        )
}

pub fn kbd(text: &str, cx: &App) -> Div {
    let t = theme(cx);
    div()
        .px(px(6.))
        .py(px(1.))
        .rounded(px(4.))
        .border_1()
        .border_color(t.border)
        .bg(t.background)
        .text_xs()
        .text_color(t.text_muted)
        .child(text.to_string())
}

// ----- popover menus ------------------------------------------------------

pub type Handler = Rc<dyn Fn(&mut Workspace, &mut Window, &mut gpui::Context<Workspace>)>;

pub enum MenuItem {
    Header(SharedString),
    Separator,
    Entry {
        label: SharedString,
        icon: Option<&'static str>,
        icon_color: Option<Hsla>,
        checked: Option<bool>,
        shortcut: Option<&'static str>,
        danger: bool,
        /// Greyed out, with the reason shown under the label.
        disabled: Option<SharedString>,
        handler: Handler,
    },
}

impl MenuItem {
    pub fn entry(
        label: impl Into<SharedString>,
        handler: impl Fn(&mut Workspace, &mut Window, &mut gpui::Context<Workspace>) + 'static,
    ) -> Self {
        MenuItem::Entry {
            label: label.into(),
            icon: None,
            icon_color: None,
            checked: None,
            shortcut: None,
            danger: false,
            disabled: None,
            handler: Rc::new(handler),
        }
    }

    pub fn icon(mut self, name: &'static str, color: Option<Hsla>) -> Self {
        if let MenuItem::Entry {
            icon, icon_color, ..
        } = &mut self
        {
            *icon = Some(name);
            *icon_color = color;
        }
        self
    }

    pub fn checked(mut self, on: bool) -> Self {
        if let MenuItem::Entry { checked, .. } = &mut self {
            *checked = Some(on);
        }
        self
    }

    pub fn shortcut(mut self, keys: &'static str) -> Self {
        if let MenuItem::Entry { shortcut, .. } = &mut self {
            *shortcut = Some(keys);
        }
        self
    }

    /// Grey the entry out with `reason` under its label (`None`: enabled).
    pub fn disabled(mut self, reason: Option<impl Into<SharedString>>) -> Self {
        if let MenuItem::Entry { disabled, .. } = &mut self {
            *disabled = reason.map(Into::into);
        }
        self
    }

    pub fn danger(mut self) -> Self {
        if let MenuItem::Entry { danger, .. } = &mut self {
            *danger = true;
        }
        self
    }
}

pub struct Menu {
    pub position: Point<Pixels>,
    /// Which corner of the menu sits at `position`.
    pub anchor: gpui::Corner,
    pub items: Vec<MenuItem>,
    pub min_width: Pixels,
}
