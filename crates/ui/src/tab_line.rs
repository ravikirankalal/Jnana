//! The active tab's line (canvas 6.15, option A): the selected tab of a
//! tab bar gets a 2px line along its bottom edge, lying on the bar's 1px
//! bottom hairline, so the bar's bottom edge reads as one line that thickens
//! and takes colour under the active tab. The colour follows the front
//! connection's environment, on both bars (canvas 6.16 v14). While the
//! window is not active it is muted (boards TabsALightBlur, TabsADarkBlur).
//!
//! The kit's `Tab` puts its children inside a padded, clipped inner box, but
//! its prefix and suffix sit directly in the tab, which is `relative`,
//! `overflow_hidden` and [`TAB_HEIGHT`] tall. So the line lives in the
//! tab's suffix: [`tab_suffix`] makes the suffix exactly the tab's height and
//! hangs the line from its bottom edge far past both ends; the tab's own clip
//! trims it to the tab's outer box, side hairlines included. Being whole
//! pixels, it lands on the hairline at 1x and 2x alike.
//!
//! ```ignore
//! let line = jnana_ui::active_tab_line_color(window, cx);
//! Tab::new().label(title).suffix(jnana_ui::tab_suffix(close, selected.then_some(line)))
//! ```

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{
    Anchor, App, Div, ElementId, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Rems,
    ScrollHandle, SharedString, Styled as _, Window, div, prelude::FluentBuilder as _, px, rems,
};

/// The kit's `TabVariant::Tab` height at the default size (and so the tab
/// bar's row): fixed pixels in the kit, not rems.
pub const TAB_HEIGHT: Pixels = px(32.);

/// The active tab's line: a documented hairline-class value, two device
/// pixels per pixel at 2x.
pub const ACTIVE_TAB_LINE: Pixels = px(2.);

/// Tab labels in both strips: 12px at the 15px base (canvas 7.13), between
/// the kit's text_sm (13.1px) and text_xs (11.25px). The kit's `Tab` sets
/// text_sm on itself after any style we give it, so the label is drawn as a
/// child ([`tab_label`]), not with `Tab::label`.
pub const TAB_LABEL_SIZE: Rems = rems(0.8);

/// A tab's label as a child at [`TAB_LABEL_SIZE`], truncated with an
/// ellipsis inside the tab's max width as the kit truncates its own label.
/// The tab gets `.aria_label(name)` for its accessible name.
pub fn tab_label(name: impl Into<SharedString>) -> Div {
    div().min_w_0().whitespace_nowrap().text_ellipsis().text_size(TAB_LABEL_SIZE).child(name.into())
}

/// One entry of [`tab_overflow_menu`]: a tab's name, whether it is the
/// selected one, and whether it is disabled.
pub struct TabMenuEntry {
    pub name: SharedString,
    pub selected: bool,
    pub disabled: bool,
}

/// The kit's tab-bar overflow menu, rebuilt because it lists `Tab::label`,
/// which our tabs leave empty ([`TAB_LABEL_SIZE`]): the same chevron
/// button, the same items (the name, the selected one checked), anchored
/// the same way. Put it first in the bar's suffix, where the kit draws its
/// own, and track the bar's scroll with `scroll`: picking an item scrolls
/// that tab into view and runs `on_pick` with its index.
pub fn tab_overflow_menu(
    id: impl Into<ElementId>,
    entries: Vec<TabMenuEntry>,
    scroll: ScrollHandle,
    on_pick: Rc<dyn Fn(usize, &mut Window, &mut App)>,
) -> impl IntoElement {
    let entries = Rc::new(entries);
    Button::new(id).xsmall().ghost().dropdown_caret(true).dropdown_menu(move |mut menu, _, _| {
        menu = menu.scrollable(true);
        for (ix, entry) in entries.iter().enumerate() {
            let scroll = scroll.clone();
            let on_pick = on_pick.clone();
            menu = menu.item(
                PopupMenuItem::new(entry.name.clone()).checked(entry.selected).disabled(entry.disabled).on_click(
                    move |_, window, cx| {
                        scroll.scroll_to_item(ix);
                        on_pick(ix, window, cx);
                    },
                ),
            );
        }
        menu
    })
    .anchor(Anchor::TopRight)
}

/// How far the line reaches past the suffix on each side; the tab's clip
/// trims it to the tab, however wide the tab is.
const OVERHANG: Pixels = px(4096.);

/// The element id of the line, for tests.
pub const ACTIVE_TAB_LINE_ID: &str = "active-tab-line";

/// The line's colour for the front connection's environment (canvas 6.16
/// v14), the same on the connection strip and the documents bar: red on
/// Production, yellow on Staging, blue otherwise (Development is an open
/// point, blue for now).
pub fn tab_line_env_color(env: Option<jnana_db::Environment>, cx: &App) -> Hsla {
    use jnana_db::Environment;
    let theme = cx.theme();
    match env {
        Some(Environment::Production) => theme.danger,
        Some(Environment::Staging) => theme.warning,
        Some(Environment::Development | Environment::Local) | None => theme.primary,
    }
}

/// The line's colour now: [`tab_line_env_color`] in the active window,
/// muted whatever the environment otherwise.
pub fn active_tab_line_color(env: Option<jnana_db::Environment>, window: &Window, cx: &App) -> Hsla {
    if window.is_window_active() { tab_line_env_color(env, cx) } else { cx.theme().muted_foreground }
}

/// A tab's suffix: `content` centred as before, in a box as tall as the tab,
/// carrying the active tab's line when `line` is its colour (the selected
/// tab) and nothing more otherwise.
pub fn tab_suffix(content: impl IntoElement, line: Option<Hsla>) -> Div {
    div().h(TAB_HEIGHT).flex().items_center().child(content).when_some(line, |this, color| {
        this.child(
            div()
                .id(ACTIVE_TAB_LINE_ID)
                // Registered for the headless tests' lookups.
                .test_support()
                .absolute()
                .bottom_0()
                .left(-OVERHANG)
                .right(-OVERHANG)
                .h(ACTIVE_TAB_LINE)
                .bg(color),
        )
    })
}
