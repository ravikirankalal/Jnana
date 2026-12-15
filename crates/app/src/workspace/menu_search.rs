//! Phase 21 (boards BH f1, PL f2): a menu with a search field on top, for
//! the switcher ("Switch connection…") and the tab list ("Find a tab on
//! …"). The field is the menu's first row; typing rebuilds the rows below
//! it, the first match is selected, ↑↓ move and ↵ picks (the one-line
//! field passes those keys on to the menu), Esc closes.

use std::rc::Rc;

use gpui_kit::base::actions::SelectDown;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::{Icon, Sizable as _};
use gpui_kit::{AppContext as _, Context, Entity, SharedString, Styled as _, Window};
use jnana_ui::AppIcon;

/// Fills the menu below the field for `query` (trimmed; empty: everything).
/// It adds the field itself first, with [`search_field`].
pub(super) type Fill = Rc<dyn Fn(PopupMenu, &Entity<InputState>, &str, &mut Window, &mut Context<PopupMenu>) -> PopupMenu>;

/// Makes `menu` searchable: a field with `placeholder`, focused as the menu
/// opens, and `fill` for its rows.
pub(super) fn searchable(menu: PopupMenu, placeholder: SharedString, fill: Fill, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    let search = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
    {
        let fill = fill.clone();
        cx.subscribe_in(&search, window, move |menu: &mut PopupMenu, state, event: &InputEvent, window, cx| {
            if !matches!(event, InputEvent::Change) {
                return;
            }
            let query = state.read(cx).value().trim().to_string();
            let (fill, state) = (fill.clone(), state.clone());
            let any = !query.is_empty();
            menu.rebuild(window, cx, move |menu, window, cx| fill(menu, &state, &query, window, cx));
            // The first match is selected, so ↵ picks it.
            if any {
                window.dispatch_action(Box::new(SelectDown), cx);
            }
        })
        .detach();
    }
    let focus = search.clone();
    cx.defer_in(window, move |_, window, cx| focus.update(cx, |s, cx| s.focus(window, cx)));
    fill(menu, &search, "", window, cx)
}

/// Fills `menu` again for the query its field holds now (rows whose data
/// changed while it is open). The kit's rebuild clears the keyboard
/// selection, so callers refill only when something shown changed.
pub(super) fn refill(menu: &Entity<PopupMenu>, search: &Entity<InputState>, fill: Fill, window: &mut Window, cx: &mut gpui_kit::App) {
    let query = search.read(cx).value().trim().to_string();
    let search = search.clone();
    menu.update(cx, |m, cx| m.rebuild(window, cx, move |menu, window, cx| fill(menu, &search, &query, window, cx)));
}

/// The search field, the menu's first row (not a pick itself).
pub(super) fn search_field(state: &Entity<InputState>) -> PopupMenuItem {
    let state = state.clone();
    PopupMenuItem::element(move |_, _| Input::new(&state).small().w_full().prefix(Icon::new(AppIcon::Search).small())).disabled(true)
}

/// Whether `text` matches `query` (case-insensitive, any part).
pub(super) fn matches(text: &str, query: &str) -> bool {
    query.is_empty() || text.to_lowercase().contains(&query.to_lowercase())
}
