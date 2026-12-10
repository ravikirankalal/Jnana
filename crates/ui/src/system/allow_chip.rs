//! AllowChip: what an agent may do here without asking ("Always allowed:
//! commits"), with its menu and Revoke (canvas component AllowChip). The
//! chip is the agent's: Agent faint behind, Agent line around, Agent text.
//! Its menu has one checkable item per kind ("Commits without asking ·
//! COMMIT · since 16:38", or "asks each time"), then Preferences › Agents….
//! Revoke takes back every Always allow of this agent here.

use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{Icon, Sizable as _, h_flex};
use gpui_kit::{App, ClickEvent, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window, div};

use super::{OnClick, Tone, words};
use crate::AppIcon;

type OnToggle = Rc<dyn Fn(&mut Window, &mut App)>;

struct Item {
    label: SharedString,
    detail: SharedString,
    on: bool,
    toggle: OnToggle,
}

#[derive(IntoElement)]
pub struct AllowChip {
    id: SharedString,
    kinds: SharedString,
    items: Vec<Item>,
    on_preferences: Option<OnToggle>,
    on_revoke: Option<OnClick>,
}

impl AllowChip {
    /// `kinds`: what is allowed, in words ("edits, commits").
    pub fn new(id: impl Into<SharedString>, kinds: impl Into<SharedString>) -> Self {
        Self { id: id.into(), kinds: kinds.into(), items: Vec::new(), on_preferences: None, on_revoke: None }
    }

    /// One kind in the menu: "Commits without asking", its detail
    /// ("COMMIT · since 16:38" or "asks each time"), whether it is on, and
    /// what choosing it does (turns it the other way).
    pub fn item(mut self, label: impl Into<SharedString>, detail: impl Into<SharedString>, on: bool, toggle: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.items.push(Item { label: label.into(), detail: detail.into(), on, toggle: Rc::new(toggle) });
        self
    }

    /// The menu's "Preferences › Agents…".
    pub fn on_preferences(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_preferences = Some(Rc::new(handler));
        self
    }

    pub fn on_revoke(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_revoke = Some(Rc::new(handler));
        self
    }

    /// The chip's words.
    pub fn text(&self) -> String {
        format!("Always allowed: {}", self.kinds)
    }

    /// A menu item's words: "Commits without asking · COMMIT · since 16:38".
    fn item_words(item: &Item) -> String {
        format!("{} · {}", item.label, item.detail)
    }

    /// The Revoke button's id ("{id}-revoke").
    pub fn revoke_id(id: &str) -> SharedString {
        format!("{id}-revoke").into()
    }
}

impl RenderOnce for AllowChip {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let agent = Tone::Agent.fg(cx);
        let text = self.text();
        let items: Rc<Vec<(String, bool, OnToggle)>> = Rc::new(self.items.iter().map(|i| (AllowChip::item_words(i), i.on, i.toggle.clone())).collect());
        let preferences = self.on_preferences.clone();
        let chip = Button::new(self.id.clone())
            .ghost()
            .small()
            .accessibility_label(text.clone())
            .border_1()
            .border_color(Tone::Agent.line(cx))
            .bg(Tone::Agent.faint(cx))
            .child(Icon::new(AppIcon::Allowed).xsmall().text_color(agent))
            .child(words(text).min_w_0().truncate().text_xs().text_color(agent))
            .child(Icon::new(AppIcon::Expanded).xsmall().text_color(agent))
            .dropdown_menu(move |mut menu, _, _| {
                for (label, on, toggle) in items.iter().cloned() {
                    menu = menu.item(PopupMenuItem::new(label).checked(on).on_click(move |_, window, cx| toggle(window, cx)));
                }
                let preferences = preferences.clone();
                menu.separator().item(PopupMenuItem::new("Preferences › Agents…").on_click(move |_, window, cx| {
                    if let Some(open) = &preferences {
                        open(window, cx);
                    }
                }))
            });
        let revoke = self.on_revoke.map(|f| {
            Button::new(AllowChip::revoke_id(&self.id)).outline().small().label("Revoke").on_click(move |e, window, cx| f(e, window, cx))
        });
        h_flex().w_full().items_center().gap_2().child(div().flex_1().min_w_0().flex().child(chip)).children(revoke)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    #[gpui_kit::test]
    fn the_chip_names_what_is_allowed_and_revoke_takes_it_back(cx: &mut TestAppContext) {
        let revoked = Rc::new(Cell::new(0));
        let seen = revoked.clone();
        let window = harness::mount(cx, move |_, _| {
            let seen = seen.clone();
            AllowChip::new("allow", "commits")
                .item("Edits without asking", "asks each time", false, |_, _| {})
                .item("Commits without asking", "COMMIT · since 16:38", true, |_, _| {})
                .on_revoke(move |_, _, _| seen.set(seen.get() + 1))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("allow").label(), Some("Always allowed: commits"));
            assert_eq!(window.find("allow-revoke").label(), Some("Revoke"));
        });
        harness::act(cx, window, |window, cx| window.click("allow-revoke", cx));
        assert_eq!(revoked.get(), 1);
    }

    #[test]
    fn a_menu_item_says_the_kind_and_since_when() {
        let item = Item { label: "Commits without asking".into(), detail: "COMMIT · since 16:38".into(), on: true, toggle: Rc::new(|_, _| {}) };
        assert_eq!(AllowChip::item_words(&item), "Commits without asking · COMMIT · since 16:38");
    }
}
