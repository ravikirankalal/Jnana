//! PickList: what an open cell can be filled with, under it as one types
//! (board `edit-schema`, phase 35): types with what they hold, tables and
//! columns a key can point to. In groups with a heading each; the one that
//! Enter takes is lit, and a last line can say what else may be typed. It is
//! drawn over everything, for a cell clips what it holds.
//!
//! Not here: the rows themselves (`MenuRow`), the field typed into
//! (`OpenCell`), which entries match (the screen), a menu opened by a button
//! (the kit's popup) and the editor's suggestions (`crate::suggest`).

use std::rc::Rc;

use gpui_kit::component::{ActiveTheme as _, ThemeStyled as _, v_flex};
use gpui_kit::{
    App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, TestSupportExt as _, Window, deferred, div, rems,
};

use crate::system::{MenuRow, words};

enum Entry {
    Heading(SharedString),
    /// A label and what is said after it.
    Item(SharedString, SharedString),
}

type OnPick = Rc<dyn Fn(usize, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct PickList {
    id: SharedString,
    entries: Vec<Entry>,
    lit: Option<usize>,
    note: Option<SharedString>,
    on_pick: Option<OnPick>,
}

impl PickList {
    /// Parts: `{id}-{n}` for each item, `{id}-heading-{n}`, `{id}-note`.
    pub fn new(id: impl Into<SharedString>) -> Self {
        Self { id: id.into(), entries: Vec::new(), lit: Some(0), note: None, on_pick: None }
    }

    /// Names the items after it ("Same type as courier_id").
    pub fn heading(mut self, words: impl Into<SharedString>) -> Self {
        self.entries.push(Entry::Heading(words.into()));
        self
    }

    pub fn item(mut self, label: impl Into<SharedString>, detail: impl Into<SharedString>) -> Self {
        self.entries.push(Entry::Item(label.into(), detail.into()));
        self
    }

    /// The item Enter takes; the first, unless said. `None` while Enter would
    /// keep what the cell holds (nothing typed or chosen yet).
    pub fn lit(mut self, item: impl Into<Option<usize>>) -> Self {
        self.lit = item.into();
        self
    }

    /// What else can be done from here ("Any type the server knows works").
    pub fn note(mut self, words: impl Into<SharedString>) -> Self {
        self.note = Some(words.into());
        self
    }

    pub fn on_pick(mut self, handler: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_pick = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for PickList {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let id = self.id;
        let small = |part: String, text: SharedString| div().px(rems(0.5)).py(rems(0.2)).text_xs().text_color(muted).child(words(text).id(SharedString::from(part)));
        let mut item = 0;
        let mut rows = Vec::new();
        for (n, entry) in self.entries.into_iter().enumerate() {
            rows.push(match entry {
                Entry::Heading(text) => small(format!("{id}-heading-{n}"), text).font_weight(FontWeight::MEDIUM).into_any_element(),
                Entry::Item(label, detail) => {
                    let (ix, on_pick) = (item, self.on_pick.clone());
                    item += 1;
                    MenuRow::new(SharedString::from(format!("{id}-{ix}")), label)
                        .hint(detail)
                        .highlighted(self.lit == Some(ix))
                        .on_click(move |_, window, cx| {
                            if let Some(on_pick) = &on_pick {
                                on_pick(ix, window, cx);
                            }
                        })
                        .into_any_element()
                }
            });
        }
        let note = self.note.map(|text| small(format!("{id}-note"), text));
        let list = v_flex()
            .id(id.clone())
            .test_support()
            .role(Role::Menu)
            .occlude()
            .mt(rems(0.2))
            .min_w(rems(16.))
            .p(rems(0.25))
            .popover_style(cx)
            .children(rows)
            .children(note);
        // Over the open cell too, which is itself drawn after the sheet.
        deferred(list).with_priority(1)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    /// Items are counted without the headings between them.
    #[gpui_kit::test]
    fn a_pick_is_told_by_its_place_among_the_items(cx: &mut TestAppContext) {
        let picked = Rc::new(RefCell::new(Vec::new()));
        let seen = picked.clone();
        let window = harness::mount(cx, move |_, _| {
            let seen = seen.clone();
            PickList::new("to")
                .heading("Same type")
                .item("couriers.id", "bigint")
                .heading("Other types")
                .item("countries.code", "char(2)")
                .note("Type to find a table")
                .on_pick(move |n, _, _| seen.borrow_mut().push(n))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let labels = harness::labels(window);
            for said in ["Same type", "couriers.id", "bigint", "Other types", "countries.code", "Type to find a table"] {
                assert!(labels.iter().any(|label| label == said), "{said} in {labels:?}");
            }
        });
        harness::act(cx, window, |window, cx| window.click("to-1-row", cx));
        assert_eq!(*picked.borrow(), [1]);
    }
}
