//! MenuRow: one item of a menu that needs more than the kit's plain
//! `PopupMenuItem::new` (board "menu-rows-scan-strip", 19 Dec 2026): a label
//! in ink or in the danger colour, an optional leading icon, a check, a quiet
//! hint or a bare key at the end, a note of its own under the label, and a
//! disabled state. It owns the row's look: 1.625 rem tall, 0.5 rem inset, 13 px
//! words, the kit's own hover and keyboard highlight (the accent fill).
//!
//! It joins the kit's `PopupMenu` rather than replacing it: `into_item` gives
//! a `PopupMenuItem` (the kit's element item) holding this row's content, so
//! the kit still owns the popup, the keyboard, the check and icon column, and
//! the click; the row only draws what the kit cannot (danger, a hint, a note).
//! Drawn on its own (`RenderOnce`) it is the same row, for a board or a panel
//! that is not a popup, with `highlighted` standing in for the kit's hover.
//!
//! Not here: an item that is only a label with an action (the kit's
//! `PopupMenuItem::new` or `.menu(label, action)`, which also show the
//! action's shortcut by themselves), a separator, a heading label or a
//! submenu (the kit's, unchanged), the menu's search field, a menu that is
//! not a popup of rows (`ViewRow`, the Views menu's own), and a selectable
//! list row (`ListRow`).

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, ClickEvent, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    div, prelude::FluentBuilder as _, rems,
};

use crate::AppIcon;
use crate::system::{Keycap, OnClick, Tone, TypeFamily, words};

/// The kit's menu item height at the default text size.
const HEIGHT: gpui_kit::Rems = gpui_kit::Rems(1.625);

/// How wide a note may be before it wraps (rem).
const NOTE_WIDTH: f32 = 15.0;

/// Names a kit menu's item from the element row inside it. The kit names only
/// its plain items; an element item's node has no name, and AccessKit takes
/// one from the label nodes inside it, by their value. A value and no label,
/// so that it is read once.
pub fn named_in_menu(row: gpui_kit::Stateful<gpui_kit::Div>, name: impl Into<SharedString>) -> gpui_kit::Stateful<gpui_kit::Div> {
    row.role(Role::Label).aria_value(name.into())
}

/// One menu row.
#[derive(Clone, IntoElement)]
pub struct MenuRow {
    id: SharedString,
    label: SharedString,
    note: Option<SharedString>,
    hint: Option<SharedString>,
    keys: Option<&'static str>,
    icon: Option<AppIcon>,
    tone: Tone,
    checked: bool,
    disabled: bool,
    highlighted: bool,
    /// The label is a data type of this family.
    family: Option<TypeFamily>,
    quiet: bool,
    /// Drawn inside a kit popup item, which gets no name of its own.
    in_popup: bool,
    on_click: Option<OnClick>,
}

impl MenuRow {
    /// `id` is unique per row in the menu: the row (`{id}`), its label
    /// (`{id}-label`), hint (`{id}-hint`) and note (`{id}-note`) are named
    /// from it.
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            note: None,
            hint: None,
            keys: None,
            icon: None,
            tone: Tone::Normal,
            checked: false,
            disabled: false,
            highlighted: false,
            family: None,
            quiet: false,
            in_popup: false,
            on_click: None,
        }
    }

    /// The row undoes something that cannot be taken back (Delete, Move to
    /// Trash, Release connection): the label, and the icon, in the danger
    /// colour. Never the default: it says what the click does, not a style.
    pub fn danger(mut self) -> Self {
        self.tone = Tone::Danger;
        self
    }

    /// A mark before the label. In a popup it takes the kit's icon column,
    /// so it lines up with the other rows' icons and checks.
    pub fn icon(mut self, icon: AppIcon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// The row's option is the one in force (a format, the front tab). In a
    /// popup the kit draws the check in its column.
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    /// The row cannot be used now. The label goes quiet; the hint should say
    /// why ("select rows first").
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// A few quiet words at the end ("keeps its connections", "F2",
    /// "select rows first").
    pub fn hint(mut self, hint: impl Into<SharedString>) -> Self {
        self.hint = Some(hint.into()).filter(|h: &SharedString| !h.trim().is_empty());
        self
    }

    /// A key or chord at the end, as bare text (`Keycap::chord`: "f2",
    /// "secondary-r"). Use a chord once per menu: a keycap's accessible id
    /// comes from its keys.
    pub fn keys(mut self, chord: &'static str) -> Self {
        self.keys = Some(chord);
        self
    }

    /// A note under the label, wrapped to 15 rem: what the row will do
    /// ("New tabs start in this schema.").
    pub fn note(mut self, note: impl Into<SharedString>) -> Self {
        self.note = Some(note.into()).filter(|n: &SharedString| !n.trim().is_empty());
        self
    }

    /// Drawn on its own: the row the keyboard or the pointer is on (the
    /// kit's accent fill). In a popup the kit decides this itself.
    pub fn highlighted(mut self, highlighted: bool) -> Self {
        self.highlighted = highlighted;
        self
    }

    /// The label is a data type: it has its family's glyph and ink.
    pub fn data_type(mut self, family: TypeFamily) -> Self {
        self.family = Some(family);
        self
    }

    /// It can be chosen, and won't do as things are: muted, with the reason
    /// as its hint.
    pub fn quiet(mut self) -> Self {
        self.quiet = true;
        self
    }

    /// The row was chosen. In a popup the kit also closes the menu.
    pub fn on_click(mut self, handler: impl Fn(&ClickEvent, &mut gpui_kit::Window, &mut App) + 'static) -> Self {
        self.on_click = Some(std::rc::Rc::new(handler));
        self
    }

    /// The row as an item of the kit's `PopupMenu`: `menu.item(row.into_item(cx))`.
    /// The kit draws the icon and check column, the highlight and the
    /// closing; this row's words, hint and note are the item's content.
    pub fn into_item(self, cx: &App) -> PopupMenuItem {
        let mut content = self.clone();
        content.in_popup = true;
        let danger = self.tone.fg(cx);
        let mut item = PopupMenuItem::element(move |_, cx| content.content(cx)).checked(self.checked).disabled(self.disabled);
        if let Some(icon) = self.icon {
            let icon = Icon::new(icon);
            item = item.icon(if self.tone == Tone::Danger { icon.text_color(danger) } else { icon });
        }
        match self.on_click {
            Some(handler) => item.on_click(move |e, w, cx| handler(e, w, cx)),
            None => item,
        }
    }

    /// What a screen reader reads after the row's name (which is the label
    /// alone, so a row is found and spoken by what it does): the hint, or
    /// the shortcut as drawn.
    fn description(&self) -> Option<SharedString> {
        self.hint.clone().or_else(|| self.keys.map(|k| Keycap::chord(k).words().clone()))
    }

    /// The words, hint and note: what both forms share.
    fn content(&self, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let ink = match self.family {
            _ if self.disabled || self.quiet => muted,
            Some(family) => family.ink(cx),
            None => self.tone.fg(cx),
        };
        // In a popup the row itself says the label (its value) and the hint
        // (its description): a `Label` node for either would say it twice.
        // Drawn as a `Label` draws its words.
        let bare = |text: SharedString| div().line_height(rems(1.25)).child(text);
        let label = match self.in_popup {
            true => bare(self.label.clone()).min_w_0().text_color(ink).into_any_element(),
            false => words(self.label.clone()).id(SharedString::from(format!("{}-label", self.id))).min_w_0().text_color(ink).into_any_element(),
        };
        let has_end = self.hint.is_some() || self.keys.is_some();
        let main: AnyElement = match &self.note {
            Some(note) => v_flex()
                .flex_1()
                .min_w_0()
                .max_w(rems(NOTE_WIDTH))
                .gap_0p5()
                .child(label)
                .child(words(note.clone()).id(SharedString::from(format!("{}-note", self.id))).text_xs().text_color(muted))
                .into_any_element(),
            None => div().flex_1().min_w_0().truncate().child(label).into_any_element(),
        };
        h_flex()
            .id(self.id.clone())
            .map(|d| match self.in_popup {
                true => named_in_menu(d, self.label.clone()).when_some(self.description(), |d, said| d.aria_description(said)),
                false => d.aria_label(self.label.clone()),
            })
            .test_support()
            .w_full()
            .min_w_0()
            .gap_4()
            .items_center()
            .child(main)
            .when(has_end, |d| {
                d.child(
                    h_flex()
                        .flex_none()
                        .gap_1()
                        .items_center()
                        .children(self.hint.clone().map(|h| match self.in_popup {
                            true => bare(h).text_xs().text_color(muted).into_any_element(),
                            false => words(h).id(SharedString::from(format!("{}-hint", self.id))).text_xs().text_color(muted).into_any_element(),
                        }))
                        .children(self.keys.map(|k| Keycap::chord(k).plain())),
                )
            })
            .into_any_element()
    }
}

impl RenderOnce for MenuRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (radius, popover_ink, fill, fill_ink) = (theme.radius, theme.popover_foreground, theme.accent, theme.accent_foreground);
        let slot = match (&self.icon, self.checked) {
            (Some(icon), _) => Some(Icon::new(*icon).xsmall()),
            (None, true) => Some(Icon::new(IconName::Check).xsmall()),
            (None, false) => None,
        };
        let slot = slot.map(|i| if self.tone == Tone::Danger { i.text_color(self.tone.fg(cx)) } else { i });
        // The family's glyph keeps its ink on a quiet row: what it is stays
        // plain, that it won't do is said by the words.
        let slot = slot.or_else(|| self.family.map(|family| Icon::new(family.icon()).xsmall().text_color(family.ink(cx))));
        let content = self.content(cx);
        h_flex()
            .id(SharedString::from(format!("{}-row", self.id)))
            .test_support()
            .role(Role::MenuItem)
            .aria_label(self.label.clone())
            .when_some(self.description(), |d, said| d.aria_description(said))
            .w_full()
            .min_h(HEIGHT)
            .px(rems(0.5))
            .gap_x_1()
            .items_center()
            .rounded(radius)
            .text_sm()
            .text_color(popover_ink)
            .when(self.highlighted && !self.disabled, |d| d.bg(fill).text_color(fill_ink))
            .when(!self.disabled && self.on_click.is_some(), |d| d.cursor_pointer())
            .when_some(self.on_click.filter(|_| !self.disabled), |d, f| d.on_click(move |e, w, cx| f(e, w, cx)))
            .children(slot)
            .child(content)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{TestAppContext, px};

    use super::*;
    use crate::system::harness;

    #[gpui_kit::test]
    fn a_row_says_its_label_then_its_hint_and_a_note_goes_under_the_label(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            v_flex()
                .w(px(320.))
                .child(MenuRow::new("mr-plain", "Rename"))
                .child(MenuRow::new("mr-hint", "Ungroup").hint("keeps its connections"))
                .child(MenuRow::new("mr-note", "Make this the default").note("New tabs start in this schema."))
                .child(MenuRow::new("mr-keys", "Scan again").keys("secondary-r"))
                .child(MenuRow::new("mr-empty", "Open").hint("  ").note(""))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let words = harness::labels(window);
            assert!(words.contains(&"keeps its connections".to_string()), "{words:?}");
            assert!(words.contains(&"New tabs start in this schema.".to_string()), "{words:?}");
            assert!(!words.iter().any(|w| w.trim().is_empty()), "an empty hint or note draws nothing: {words:?}");
            assert!(window.find("mr-hint-hint").bounds().left() > window.find("mr-hint-label").bounds().right(), "the hint is at the end");
            assert!(window.find("mr-note-note").bounds().top() >= window.find("mr-note-label").bounds().bottom(), "the note is under the label");
            assert_eq!(window.find("mr-plain-row").bounds().size.height, window.find("mr-hint-row").bounds().size.height, "every plain row is one height");
            // 1.625 rem is 24.375 px at the harness's 15 px rem; the window lays out on whole device pixels (2x), so 24.5 px is the same height.
            assert!((window.find("mr-plain-row").bounds().size.height - HEIGHT.to_pixels(window.rem_size())).abs() <= px(0.25), "a plain row is 1.625 rem tall");
        });
    }

    #[gpui_kit::test]
    fn every_row_is_a_menu_item_named_by_its_label_and_described_by_its_hint(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            v_flex()
                .w(px(320.))
                .child(MenuRow::new("mr-quit", "Quit Jnana").hint("⌘Q"))
                .child(MenuRow::new("mr-about", "About Jnana"))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            use gpui_kit::test::TestQueryExt as _;
            let said: Vec<(Option<String>, Option<String>)> = window
                .find_all_by_role(Role::MenuItem)
                .iter()
                .map(|e| (e.label().map(str::to_string), e.description().map(str::to_string)))
                .collect();
            assert_eq!(said, [(Some("Quit Jnana".into()), Some("⌘Q".into())), (Some("About Jnana".into()), None)]);
        });
    }

    #[gpui_kit::test]
    fn the_slot_takes_an_icon_or_a_check_and_a_disabled_row_ignores_clicks(cx: &mut TestAppContext) {
        let clicks = Rc::new(Cell::new(0));
        let (live, dead) = (clicks.clone(), clicks.clone());
        let window = harness::mount(cx, move |_, _| {
            let (live, dead) = (live.clone(), dead.clone());
            v_flex()
                .w(px(320.))
                .child(MenuRow::new("mr-bare", "Copy value"))
                .child(MenuRow::new("mr-check", "Raw text").checked(true))
                .child(MenuRow::new("mr-danger", "Delete…").icon(AppIcon::FileDelete).danger().on_click(move |_, _, _| live.set(live.get() + 1)))
                .child(MenuRow::new("mr-off", "Selected rows").disabled(true).hint("select rows first").on_click(move |_, _, _| dead.set(dead.get() + 100)))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert!(window.find("mr-check-label").bounds().left() > window.find("mr-bare-label").bounds().left(), "a check takes a column the bare row lacks");
            assert!(window.find("mr-danger-label").bounds().left() > window.find("mr-bare-label").bounds().left(), "an icon takes the same column");
        });
        harness::act(cx, window, |window, cx| window.click("mr-danger-row", cx));
        harness::act(cx, window, |window, cx| window.click("mr-off-row", cx));
        assert_eq!(clicks.get(), 1, "the live row was chosen once, the disabled row never");
    }

    #[gpui_kit::test]
    fn in_a_popup_the_label_stands_once_in_the_tree(cx: &mut TestAppContext) {
        use gpui_kit::component::menu::PopupMenu;
        let built = std::cell::RefCell::new(None);
        let window = harness::mount(cx, move |window, cx| {
            let row = |menu: PopupMenu, _: &mut Window, cx: &mut gpui_kit::Context<PopupMenu>| {
                menu.item(MenuRow::new("mr-pop", "Make this the default").note("New tabs start there.").into_item(cx))
            };
            built.borrow_mut().get_or_insert_with(|| PopupMenu::build(window, cx, row)).clone().into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("mr-pop").value(), Some("Make this the default"));
            assert!(window.try_find("mr-pop-label").is_none(), "no second node of it");
            assert!(window.try_find("mr-pop-note").is_some(), "the note is read still");
        });
    }

    #[gpui_kit::test]
    fn as_a_kit_item_it_keeps_the_flags_the_kit_acts_on(cx: &mut TestAppContext) {
        harness::setup(cx);
        cx.update(|cx| {
            let item = MenuRow::new("mr-item", "Delete group…").danger().checked(true).disabled(true).icon(AppIcon::FileDelete).into_item(cx);
            match item {
                PopupMenuItem::ElementItem { disabled, checked, icon, .. } => {
                    assert!(disabled && checked && icon.is_some(), "the kit reads disabled, checked and icon from the item");
                }
                _ => panic!("a menu row is the kit's element item"),
            }
        });
    }
}
