//! The location row's schema menu (moved from the shell in phase 4 step
//! 7.3): the session's schemas with their object counts from the
//! [`SchemaCatalog`], the current one checked, and the exact statement a
//! switch runs.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::{App, ElementId, InteractiveElement as _, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, rems};
use uuid::Uuid;

use crate::{ConnectionRegistry, SchemaCatalog, SessionKey};

/// The schema menu; the shell places it and says what a pick does.
pub struct SchemaMenu;

/// "3 objects".
pub fn objects_label(n: usize) -> String {
    format!("{} object{}", jnana_db::fmt::count(n as u64), if n == 1 { "" } else { "s" })
}

impl SchemaMenu {
    /// The schemas of a connection with their object counts, from the
    /// catalog, in snapshot order; the session's current schema is listed
    /// even when it holds no objects yet.
    pub fn choices(id: Uuid, current: Option<&SharedString>, cx: &App) -> Vec<(SharedString, usize)> {
        let mut choices = SchemaCatalog::global(cx).read(cx).schema_names(id, cx);
        if let Some(current) = current
            && !choices.iter().any(|(name, _)| name == current)
        {
            choices.insert(0, (current.clone(), 0));
        }
        choices
    }

    /// The menu over `choices`; `pick` switches the session to a schema.
    pub fn build(
        menu: PopupMenu,
        key: SessionKey,
        current: Option<SharedString>,
        choices: &[(SharedString, usize)],
        hover: &Rc<RefCell<Option<SharedString>>>,
        pick: Rc<dyn Fn(SharedString, &mut Window, &mut App)>,
    ) -> PopupMenu {
        hover.borrow_mut().take();
        let mut menu = menu.label("Schema for this session");
        for (name, count) in choices {
            let is_current = current.as_ref() == Some(name);
            let (row_name, item_name, hover_name) = (name.clone(), name.clone(), name.clone());
            let hover = hover.clone();
            let meta = objects_label(*count);
            let pick = pick.clone();
            menu = menu.item(
                PopupMenuItem::element(move |_, cx| {
                    let hover = hover.clone();
                    let hover_name = hover_name.clone();
                    let row = h_flex().id(ElementId::Name(format!("schema-choice-{hover_name}").into()));
                    jnana_ui::system::named_in_menu(row, format!("{row_name}, {meta}"))
                        .w_full()
                        .gap_3()
                        .on_hover(move |hovered, window, _| {
                            let mut slot = hover.borrow_mut();
                            if *hovered {
                                *slot = Some(hover_name.clone());
                            } else if slot.as_ref() == Some(&hover_name) {
                                *slot = None;
                            }
                            window.refresh();
                        })
                        .child(div().flex_1().child(row_name.clone()))
                        .child(div().text_xs().text_color(cx.theme().muted_foreground).child(meta.clone()))
                })
                .checked(is_current)
                .on_click(move |_, window, cx| pick(item_name.clone(), window, cx)),
            );
        }
        // The statement for the schema under the pointer, else for the first
        // one that is not current.
        let fallback = choices.iter().map(|(n, _)| n.clone()).find(|n| current.as_ref() != Some(n));
        let hover = hover.clone();
        menu.separator().item(
            PopupMenuItem::element(move |_, cx| {
                let target = hover.borrow().clone().or_else(|| fallback.clone());
                let sql = target.and_then(|t| ConnectionRegistry::global(cx).read(cx).schema_switch_sql(key, &t));
                let theme = cx.theme();
                // Word by word, so the sentence wraps inside the menu; the
                // statement in the editor's font.
                let words = |text: &str| text.split_whitespace().map(|w| div().child(w.to_string())).collect::<Vec<_>>();
                let said = match &sql {
                    Some(sql) => format!("Switching runs {sql} on this session."),
                    None => "Switching changes the schema of this session only.".to_string(),
                };
                let note = jnana_ui::system::named_in_menu(h_flex().id("schema-switch-note"), said)
                    .w(rems(15.))
                    .flex_wrap()
                    .gap_x_1()
                    .text_xs()
                    .text_color(theme.muted_foreground);
                match sql {
                    Some(sql) => note
                        .children(words("Switching runs"))
                        .children(
                            sql.split_whitespace()
                                .map(|w| div().font_family(theme.mono_font_family.clone()).text_color(theme.foreground).child(w.to_string()))
                                .collect::<Vec<_>>(),
                        )
                        .children(words("on this session.")),
                    None => note.children(words("Switching changes the schema of this session only.")),
                }
            })
            .disabled(true),
        )
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn object_counts() {
        assert_eq!(super::objects_label(1), "1 object");
        assert_eq!(super::objects_label(1200), "1,200 objects");
    }
}
