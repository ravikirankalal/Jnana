//! ⇧F10: the right-click menu of the item that has the keyboard, opened at the
//! item. The item records where it is drawn, and the key presses the right
//! button there, so the menu is the one the pointer gets, with its arrows,
//! its Esc and its focus back.
//!
//! Not here: the menus (each item's owner), and which item has the keyboard.
//! A terminal's and Activity's blocks open theirs themselves
//! (`jnana_terminal::OpenBlockMenu`).

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::base::ElementExt;
use gpui_kit::{App, Bounds, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent, ParentElement, Pixels, PlatformInput, Window, point, px};

/// Where the item with the keyboard was last drawn.
#[derive(Clone, Default)]
pub struct ItemAnchor(Rc<Cell<Option<Bounds<Pixels>>>>);

impl ItemAnchor {
    /// Forgets the place: the owner's render calls it before its items are
    /// drawn, so an item scrolled out of sight opens nothing.
    pub fn clear(&self) {
        self.0.set(None);
    }

    /// `element`, which records its place while it is the `current` item.
    pub fn mark<E: ElementExt + ParentElement>(&self, element: E, current: bool) -> E {
        if !current {
            return element;
        }
        let at = self.0.clone();
        element.on_prepaint(move |bounds, _, _| at.set(Some(bounds)))
    }

    /// Opens the item's right-click menu, near the item's start. Whether
    /// there was an item in sight.
    pub fn open_menu(&self, window: &mut Window, cx: &mut App) -> bool {
        self.open_menu_across(self, window, cx)
    }

    /// As [`Self::open_menu`] for a cell, which records no place of its own:
    /// this is its row, `column` its column's header.
    pub fn open_menu_across(&self, column: &ItemAnchor, window: &mut Window, cx: &mut App) -> bool {
        let (Some(row), Some(column)) = (self.0.get(), column.0.get()) else { return false };
        let position = point(column.left() + (column.size.width / 2.).min(px(32.)), row.center().y);
        // After this key press is done with: the press is a dispatch of its own.
        window.defer(cx, move |window, cx| {
            let (button, modifiers, click_count) = (MouseButton::Right, Modifiers::default(), 1);
            window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { button, position, modifiers, click_count, first_mouse: false }), cx);
            window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { button, position, modifiers, click_count }), cx);
        });
        true
    }
}
