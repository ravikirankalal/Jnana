//! Which of Jnana's dropdown menus is open (Run 8: a run went through while
//! the connection's menu was open). The user's rule, 16 Dec: no agent action
//! starts while any overlay panel or prompt is open. A kit dropdown menu
//! keeps its open state inside the kit, so every menu reports it here
//! through [`menu_open_tracker`], passed to its `on_open_change`: opening
//! marks it, closing clears it (Esc, a click outside, or picking an item).

use gpui_kit::{App, Global, SharedString, Window};

/// The menus open now, by the words that name them ("the tab menu").
#[derive(Default)]
struct OpenMenus(Vec<SharedString>);

impl Global for OpenMenus {}

/// For a dropdown menu's `on_open_change`: marks the menu named `name`
/// open or closed. One per menu; new menus use it too.
///
/// ```ignore
/// button.dropdown_menu(build).on_open_change(jnana_ui::menu_open_tracker("the tab menu"))
/// ```
pub fn menu_open_tracker(name: impl Into<SharedString>) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
    let name = name.into();
    move |open, _, cx| set_menu_open(name.clone(), *open, cx)
}

/// Marks the menu named `name` open or closed.
pub fn set_menu_open(name: SharedString, open: bool, cx: &mut App) {
    let menus = &mut cx.default_global::<OpenMenus>().0;
    menus.retain(|m| *m != name);
    if open {
        menus.push(name);
    }
}

/// The menu open now (the last opened), if any.
pub fn open_menu(cx: &App) -> Option<SharedString> {
    cx.try_global::<OpenMenus>().and_then(|m| m.0.last().cloned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui_kit::test]
    fn a_menu_is_open_until_it_closes(cx: &mut gpui_kit::TestAppContext) {
        cx.update(|cx| {
            assert_eq!(open_menu(cx), None);
            set_menu_open("the tab menu".into(), true, cx);
            set_menu_open("the agent's menu".into(), true, cx);
            assert_eq!(open_menu(cx).as_deref(), Some("the agent's menu"));
            set_menu_open("the agent's menu".into(), false, cx);
            assert_eq!(open_menu(cx).as_deref(), Some("the tab menu"));
            set_menu_open("the tab menu".into(), false, cx);
            assert_eq!(open_menu(cx), None);
        });
    }
}
