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
    Anchor, AnyElement, App, Div, ElementId, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Rems,
    ScrollHandle, SharedString, Styled as _, Window, div, prelude::FluentBuilder as _, px, rems,
};

use crate::{AppIcon, PopupTrigger as _};

/// The kit's `TabVariant::Tab` height at the large size (and so the tab
/// bar's row): fixed pixels in the kit, not rems. Phase 21 (decision 9):
/// large tabs in a 38 px title bar.
pub const TAB_HEIGHT: Pixels = px(36.);

/// The one bar's height (phase 21, decision 9): the title bar, which holds
/// the tabs. Bar geometry, like the kit's own 34 px.
pub const TITLE_BAR_HEIGHT: Pixels = px(38.);

/// A tab's start inset before its kind icon: 4 px (12 in board PR, 20 Dec:
/// with the title's end tight, the distance from a title to the next tab's
/// icon was 20 px; it is now 8: this inset and the kit's 4 px gap).
pub const TAB_INSET: Pixels = px(4.);

/// A tab's kind icon (decision 9): 16 px, Lucide's 2-unit stroke on its
/// 24-unit grid drawing 1.33 px.
pub const TAB_ICON: Pixels = px(16.);

/// The slot after the title for a tab's one state mark (decision 10):
/// always this wide, so a mark appearing never moves the title.
pub const TAB_STATE_SLOT: Pixels = px(16.);

/// What a tab holds, for its kind icon's hue (decision 10, board KD).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabKind {
    Scratch,
    Query,
    /// A tab on a .sql file: the query's hue.
    File,
    Table,
    /// A view or a materialized view (phase 37), told apart by their icons.
    View,
    Terminal,
    /// A table's schema (phase 34): the table's hue, told apart by its icon.
    Schema,
}

impl TabKind {
    /// The kind of the tab a table or view opens in.
    pub fn for_object(kind: jnana_db::ObjectKind) -> Self {
        use jnana_db::ObjectKind;
        match kind {
            ObjectKind::Table => Self::Table,
            ObjectKind::View | ObjectKind::MaterializedView => Self::View,
        }
    }

    /// Its kind icon's colour: the kind's hue on the front tab, moved 18 %
    /// toward the bar's colour on a back tab. Scratch is ink.
    pub fn hue(self, front: bool, cx: &App) -> Hsla {
        use gpui_kit::component::Colorize as _;
        let theme = cx.theme();
        let hue = match self {
            TabKind::Scratch => theme.foreground,
            TabKind::Query | TabKind::File => crate::Accent::TabQuery.color(cx),
            TabKind::Table | TabKind::Schema => crate::Accent::TabTable.color(cx),
            TabKind::View => crate::Accent::TabView.color(cx),
            TabKind::Terminal => crate::Accent::TabTerminal.color(cx),
        };
        // In Oklab: the kit's `mix` moves the hue by `factor` toward the
        // other colour (the reverse of its lightness), so a back tab's icon
        // took 82 % of the title bar's blue (build 11: queries lavender,
        // tables teal).
        if front { hue } else { hue.mix_oklab(theme.title_bar, 0.82) }
    }
}

/// What every kind icon's drawing reaches in its [`TAB_ICON`] box, so that a
/// table does not look smaller than a pencil.
pub const TAB_ICON_EXTENT: Pixels = px(14.);

/// The size `icon` is drawn at for its drawing to reach
/// [`TAB_ICON_EXTENT`]: the square may spill over the 16 px box, never the
/// drawing. The stroke stays near 1.33 px (1.27 to 1.4).
pub fn tab_icon_size(icon: AppIcon) -> Pixels {
    TAB_ICON_EXTENT * (24. / icon.ink())
}

/// The glyph size of a command in the title bar: a picture as a kind icon, a
/// small sign at [`BAR_ICON`]. Back and Forward are bare chevrons that fill
/// little more than half their square, so they are drawn larger (the user,
/// 27 Dec 2026: they looked smaller than the rest).
pub fn bar_glyph_size(icon: AppIcon) -> Pixels {
    match icon {
        AppIcon::Back | AppIcon::Forward => px(19.),
        _ if icon.is_sign() => BAR_ICON,
        _ => tab_icon_size(icon),
    }
}

/// `icon` centred in the 16 px box every tab keeps for it, so that titles
/// stand where they stood whatever its optical size.
pub fn tab_icon_box(icon: impl IntoElement) -> Div {
    div().size(TAB_ICON).flex().flex_none().items_center().justify_center().child(icon)
}

/// A tab's prefix: the inset, then `icon` in its 16 px box, 8 px before the
/// title. The kit pads the title's box by 16 px at the large size; the
/// prefix's negative end margin takes 8 of them back.
pub fn tab_prefix(icon: impl IntoElement) -> Div {
    div().flex().items_center().flex_none().pl(TAB_INSET).mr(px(-8.)).child(tab_icon_box(icon).id("tab-icon").test_support())
}

/// `icon` at its optical size ([`tab_icon_size`]).
pub fn tab_icon(icon: AppIcon) -> gpui_kit::component::Icon {
    // As the icon's own size, not only its style: the kit's icon-only tab
    // (the pinned scratch tab) restyles its icon to 1 rem, 15 px; the
    // icon's size is applied after that and wins.
    let size = tab_icon_size(icon);
    gpui_kit::component::Icon::new(icon).size(size).with_size(gpui_kit::component::Size::Size(size))
}

/// A kind icon in its [`TabKind::hue`].
pub fn tab_kind_icon(icon: AppIcon, kind: TabKind, front: bool, cx: &App) -> gpui_kit::component::Icon {
    tab_icon(icon).text_color(kind.hue(front, cx))
}

/// The room a tab behind the front one adds at its end for its ✕, which lies
/// there while the pointer is over it and covers none of the title: with what
/// the kit already leaves after a title (12.75 px), [`TAB_CLOSE_ICON`] fits.
pub const TAB_CLOSE_ROOM: Pixels = px(4.);

/// The same after a state mark, which leaves only 4.75 px.
pub const TAB_CLOSE_ROOM_MARKED: Pixels = px(12.);

/// The tab's side border, which the ✕ reaches over (a hairline).
pub const TAB_BORDER: Pixels = px(1.);

/// Every command icon in the title bar / tab bar row (decision 12, boards
/// PR and KD): 16 px like the kind icons, so Lucide's 2-unit stroke draws
/// the same 1.33 px.
pub const BAR_ICON: Pixels = px(16.);
/// The "+"'s ▾ beside it: 16 px like every icon in the row (the user's
/// decision, 14 Dec 2026), in the kit's xsmall box (1.25 rem, 18.75 px).
pub const BAR_CHEVRON: Pixels = px(16.);
/// A tab's close ✕: 16 px like every icon in the row (the user's decision,
/// 14 Dec 2026), in the kit's xsmall box.
pub const TAB_CLOSE_ICON: Pixels = px(16.);

/// A command in the title bar / tab bar row: ghost, the kit's small icon
/// button's 24-unit hit box (1.5 rem, unchanged), its glyph at
/// [`BAR_ICON`] (the kit sizes a button's icon to the button: 0.875 rem,
/// 13 px at Jnana's 15 px rem, for small; 11 px for xsmall; a child icon
/// keeps its own size). A button that had the xsmall hit box keeps it with
/// `.size_5()`. The caller adds its label, tooltip, state and click as on
/// any kit Button.
pub fn bar_icon_button(id: impl Into<ElementId>, icon: impl Into<gpui_kit::component::Icon>) -> Button {
    bar_glyph_button(id, icon.into().size(BAR_ICON)).size_6()
}

/// The "+"'s ▾: [`BAR_CHEVRON`] in the kit's xsmall hit box (1.25 rem).
pub fn bar_chevron_button(id: impl Into<ElementId>, icon: impl Into<gpui_kit::component::Icon>) -> Button {
    bar_glyph_button(id, icon.into().size(BAR_CHEVRON)).size_5()
}

/// A tab's close ✕: [`TAB_CLOSE_ICON`] in the kit's xsmall hit box.
pub fn tab_close_button(button: Button, icon: impl Into<gpui_kit::component::Icon>) -> Button {
    button.ghost().xsmall().child(icon.into().size(TAB_CLOSE_ICON)).size_5().p_0()
}

fn bar_glyph_button(id: impl Into<ElementId>, icon: gpui_kit::component::Icon) -> Button {
    Button::new(id).ghost().small().child(icon).p_0()
}

/// The state slot after a tab's title, holding at most one mark.
pub fn tab_state_slot(mark: Option<gpui_kit::AnyElement>) -> Div {
    div().flex().flex_none().items_center().justify_center().w(TAB_STATE_SLOT).ml_1().children(mark)
}

/// The mark after a tab's title, with no dead room. The kit pads the title's
/// box by 16 px at its end; a negative end margin takes all 16 back, so the
/// box ends at the title (or after the mark). The slot is 16 px wide only
/// while a mark is in it: none, and the title ends the box. The title never
/// moves either way, since the mark comes after it.
pub fn tab_title_mark(mark: Option<gpui_kit::AnyElement>) -> AnyElement {
    let slot = div().flex().flex_none().items_center().justify_center().mr(px(-16.));
    match mark {
        Some(mark) => slot.w(TAB_STATE_SLOT).ml_1().child(mark).id("tab-mark").test_support().into_any_element(),
        None => slot.into_any_element(),
    }
}

/// The active tab's line: a documented hairline-class value, two device
/// pixels per pixel at 2x.
pub const ACTIVE_TAB_LINE: Pixels = px(2.);

/// Tab titles: 13px at the 15px base (phase 21, decision 9; 12px before).
/// The kit's `Tab` sets text_sm on itself after any style we give it, so
/// the label is drawn as a child ([`tab_label`]), not with `Tab::label`.
pub const TAB_LABEL_SIZE: Rems = rems(13. / 15.);

/// A tab's label as a child at [`TAB_LABEL_SIZE`], truncated with an
/// ellipsis inside the tab's max width as the kit truncates its own label.
/// The tab gets `.aria_label(name)` for its accessible name.
///
/// The title starts 5 px after the icon's right edge: the prefix takes 8 px
/// back, the kit's gap is 4 and its title padding 16, which made 12; a 7 px
/// negative start margin here (not on the kit's box, which would slide under
/// the icon) closes it to 5. The tab is 7 px narrower for it.
pub fn tab_label(name: impl Into<SharedString>) -> impl IntoElement {
    let title = div().min_w_0().ml(px(-7.)).whitespace_nowrap().text_ellipsis().text_size(TAB_LABEL_SIZE).child(name.into());
    title.id("tab-title").test_support()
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
    Button::new(id).xsmall().ghost().dropdown_caret(true).opens_a_popup().dropdown_menu(move |mut menu, _, _| {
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
    .on_open_change(crate::menu_open_tracker("the tab list"))
}

/// How far the line reaches past the suffix on each side; the tab's clip
/// trims it to the tab, however wide the tab is.
const OVERHANG: Pixels = px(4096.);

/// The element id of the line, for tests.
pub const ACTIVE_TAB_LINE_ID: &str = "active-tab-line";

/// The line's colour for the front connection's environment (canvas 6.16
/// v14), the same on the connection strip and the documents bar: red on
/// Production, yellow on Staging, the accent otherwise (Development is an
/// open point, the accent for now).
pub fn tab_line_env_color(env: Option<jnana_db::Environment>, cx: &App) -> Hsla {
    use jnana_db::Environment;
    let theme = cx.theme();
    match env {
        Some(Environment::Production) => theme.danger,
        Some(Environment::Staging) => theme.warning,
        Some(Environment::Development | Environment::Local) | None => theme.ring,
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

#[cfg(test)]
mod tests {
    use super::*;
    use jnana_db::ObjectKind;

    /// Every icon a tab can carry, by kind: its drawing reaches the same
    /// extent in the same box. (The box itself is checked on the drawn row,
    /// `app/tests/tab_strip.rs`.)
    #[test]
    fn every_tab_icon_draws_the_same_extent() {
        let icons = [
            (TabKind::Scratch, AppIcon::Scratch),
            (TabKind::Query, AppIcon::Query),
            (TabKind::File, AppIcon::Scripts),
            (TabKind::Table, AppIcon::for_object(ObjectKind::Table)),
            (TabKind::View, AppIcon::for_object(ObjectKind::View)),
            (TabKind::View, AppIcon::for_object(ObjectKind::MaterializedView)),
            (TabKind::Terminal, AppIcon::Terminal),
            (TabKind::Terminal, AppIcon::Agent),
            (TabKind::Schema, AppIcon::SchemaMap),
            (TabKind::Schema, AppIcon::Write),
        ];
        for (kind, icon) in icons {
            let extent = f32::from(tab_icon_size(icon)) * icon.ink() / 24.;
            assert!((extent - f32::from(TAB_ICON_EXTENT)).abs() < 0.5, "{kind:?} {icon:?}: {extent}");
            assert!(extent <= f32::from(TAB_ICON), "{icon:?} is not clipped");
            let stroke = f32::from(tab_icon_size(icon)) * 2. / 24.;
            assert!((1.25..1.45).contains(&stroke), "{icon:?}: stroke {stroke}");
        }
    }
}
