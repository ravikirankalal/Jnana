//! PickList: what an open cell can be filled with, under it as one types
//! (board `edit-schema`, phase 35): types with what they hold, tables and
//! columns a key can point to. In groups with a heading each: what fits first,
//! and what won't do as things are last, muted, with its reason, still to be
//! chosen. A data type has its family's look. The one that Enter takes is lit
//! and kept in view, and a last line can say what else may be typed. It is
//! drawn over everything, for a cell clips what it holds, under the element it
//! is a child of and moving with it, or over that where there is more room.
//! The keyboard stays in the field; a screen reader hears the lit entry, its
//! group, its place and how many there are, each time one of them changes.
//!
//! Not here: the rows themselves (`MenuRow`), the field typed into
//! (`OpenCell`), which entries match (the screen), a menu opened by a button
//! (the kit's popup) and the editor's suggestions (`crate::suggest`).

use std::rc::Rc;

use gpui_kit::component::{ActiveTheme as _, ThemeStyled as _, v_flex};
use gpui_kit::{
    Anchor, App, AvailableSpace, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Role, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, anchored, canvas, deferred, div, point, px, rems, size,
};

use crate::system::{MenuRow, TypeFamily, said_aloud, words};

/// Kept clear between the list and its cell (rem), and the window's edge (px).
const GAP: f32 = 0.2;
const EDGE: f32 = 8.;

enum Entry {
    Heading(SharedString),
    Item(Item),
}

struct Item {
    label: SharedString,
    /// What is said after it: what it holds, or why it won't do.
    detail: SharedString,
    family: Option<TypeFamily>,
    fits: bool,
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
    /// A child of the cell it belongs to, which it finds its place by. Parts:
    /// `{id}-{n}` for each item, `{id}-heading-{n}`, `{id}-note`, `{id}-said`.
    pub fn new(id: impl Into<SharedString>) -> Self {
        Self { id: id.into(), entries: Vec::new(), lit: Some(0), note: None, on_pick: None }
    }

    /// Names the items after it ("Same type as courier_id").
    pub fn heading(mut self, words: impl Into<SharedString>) -> Self {
        self.entries.push(Entry::Heading(words.into()));
        self
    }

    pub fn item(mut self, label: impl Into<SharedString>, detail: impl Into<SharedString>) -> Self {
        self.entries.push(Entry::Item(Item { label: label.into(), detail: detail.into(), family: None, fits: true }));
        self
    }

    fn last(mut self, with: impl FnOnce(&mut Item)) -> Self {
        if let Some(Entry::Item(item)) = self.entries.last_mut() {
            with(item);
        }
        self
    }

    /// The item just added is a data type of this family.
    pub fn data_type(self, family: TypeFamily) -> Self {
        self.last(|item| item.family = Some(family))
    }

    /// The item just added won't do as things are; its detail says why.
    pub fn unfit(self) -> Self {
        self.last(|item| item.fits = false)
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
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.id;
        let kept = window.use_keyed_state(SharedString::from(format!("{id}-lit")), cx, |_, _| (ScrollHandle::new(), None::<usize>));
        let (scroll, went) = kept.read(cx).clone();
        if went != self.lit {
            // Its place among all the lines, headings too.
            let places = self.entries.iter().enumerate().filter(|(_, entry)| matches!(entry, Entry::Item(_)));
            if let Some((place, _)) = self.lit.and_then(|lit| places.map(|(place, _)| (place, ())).nth(lit)) {
                scroll.scroll_to_item(place);
            }
            kept.update(cx, |kept, _| kept.1 = self.lit);
        }
        let (muted, border) = (cx.theme().muted_foreground, cx.theme().border);
        let mut heading = None;
        let mut items: Vec<(&Item, Option<&SharedString>)> = Vec::new();
        for entry in &self.entries {
            match entry {
                Entry::Heading(words) => heading = Some(words),
                Entry::Item(item) => items.push((item, heading)),
            }
        }
        let count = items.len();
        let said = match self.lit.and_then(|lit| Some((lit, items.get(lit)?))) {
            Some((lit, (item, heading))) => {
                let parts = [Some(&item.label), Some(&item.detail).filter(|detail| !detail.is_empty()), *heading];
                let parts: Vec<&str> = parts.into_iter().flatten().map(|part| &**part).collect();
                format!("{}, {} of {count}", parts.join(", "), lit + 1)
            }
            None if count == 1 => "1 choice".to_string(),
            None => format!("{count} choices"),
        };
        let small = |part: String, text: SharedString| div().px(rems(0.5)).py(rems(0.2)).text_xs().text_color(muted).child(words(text).id(SharedString::from(part)));
        let mut item = 0;
        let mut rows = Vec::new();
        for (n, entry) in self.entries.into_iter().enumerate() {
            rows.push(match entry {
                Entry::Heading(text) => {
                    let heading = small(format!("{id}-heading-{n}"), text).font_weight(FontWeight::MEDIUM);
                    // Each group after the first is set apart.
                    let heading = if n == 0 { heading } else { heading.mt_1().pt_1p5().border_t_1().border_color(border) };
                    heading.into_any_element()
                }
                Entry::Item(Item { label, detail, family, fits }) => {
                    let (ix, on_pick) = (item, self.on_pick.clone());
                    item += 1;
                    let mut row = MenuRow::new(SharedString::from(format!("{id}-{ix}")), label).hint(detail).highlighted(self.lit == Some(ix));
                    if let Some(family) = family {
                        row = row.data_type(family);
                    }
                    if !fits {
                        row = row.quiet();
                    }
                    let row = row.on_click(move |_, window, cx| {
                        if let Some(on_pick) = &on_pick {
                            on_pick(ix, window, cx);
                        }
                    });
                    row.into_any_element()
                }
            });
        }
        let note = self.note.map(|text| small(format!("{id}-note"), text));
        let list = v_flex()
            .id(id.clone())
            .test_support()
            .role(Role::Menu)
            .occlude()
            .min_w(rems(16.))
            .max_w(rems(32.))
            // Never so tall that it fits neither under nor over its cell.
            .max_h(window.viewport_size().height * 0.45)
            .overflow_y_scroll()
            .track_scroll(&scroll)
            .p(rems(0.25))
            .popover_style(cx)
            .children(rows)
            .children(note)
            .child(said_aloud(format!("{id}-said"), said));
        // Placed once the cell's own place is known, in the same frame, so it
        // moves with a cell that is scrolled. Over the open cell too, which is
        // itself drawn after the sheet.
        canvas(
            move |cell, window, cx| {
                let gap = rems(GAP).to_pixels(window.rem_size());
                let placed = anchored().attach(cell, Anchor::BottomLeft).anchor(Anchor::TopLeft).offset(point(px(0.), gap)).snap_to_window_with_margin(px(EDGE));
                let mut list = deferred(placed.child(list)).with_priority(1).into_any_element();
                list.prepaint_as_root(cell.origin, size(AvailableSpace::MaxContent, AvailableSpace::MaxContent), window, cx);
                list
            },
            |_, mut list, window, cx| list.paint(window, cx),
        )
        .absolute()
        .inset_0()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    /// Under its cell where there is room, over it where there isn't, whole in
    /// the window either way.
    #[gpui_kit::test]
    fn it_opens_to_the_side_with_room(cx: &mut TestAppContext) {
        let top = Rc::new(RefCell::new(40.));
        let shown = top.clone();
        let window = harness::mount_sized(cx, 500., 400., move |_, _| {
            let list = (0..4).fold(PickList::new("types"), |list, n| list.item(format!("type {n}"), "of some kind"));
            let cell = div().id("cell").test_support().absolute().left(px(300.)).top(px(*shown.borrow())).w(px(120.)).h(px(26.));
            cell.child(list).into_any_element()
        });
        for at in [40., 60., 360.] {
            *top.borrow_mut() = at;
            harness::look(cx, window, |window, _| {
                let (cell, list) = (window.find("cell").bounds(), window.find("types").bounds());
                if at < 200. {
                    assert!(list.top() >= cell.bottom() && list.top() < cell.bottom() + px(10.), "under it, and moving with it: {list:?}");
                } else {
                    assert!(list.bottom() <= cell.top() && list.bottom() > cell.top() - px(10.), "over it: {list:?}");
                }
                assert!(list.top() >= px(0.) && list.bottom() <= px(400.) && list.right() <= px(500.), "in the window: {list:?}");
            });
        }
    }

    /// What won't do is offered all the same, and says so and why, also aloud.
    #[gpui_kit::test]
    fn an_unfit_entry_says_why_and_can_be_picked(cx: &mut TestAppContext) {
        let picked = Rc::new(RefCell::new(Vec::new()));
        let seen = picked.clone();
        let window = harness::mount(cx, move |_, _| {
            let seen = seen.clone();
            PickList::new("types")
                .heading("Fits text")
                .item("varchar", "any length")
                .data_type(TypeFamily::Text)
                .heading("Can't be converted")
                .item("date", "needs a USING")
                .data_type(TypeFamily::Time)
                .unfit()
                .lit(1)
                .on_pick(move |n, _, _| seen.borrow_mut().push(n))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| assert_eq!(window.find("types-said").value(), Some("date, needs a USING, Can't be converted, 2 of 2")));
        harness::act(cx, window, |window, cx| window.click("types-1-row", cx));
        assert_eq!(*picked.borrow(), [1]);
    }

    /// The field keeps the focus, so the lit entry is said: which, its group,
    /// its place and how many.
    #[gpui_kit::test]
    fn the_lit_entry_is_said_aloud(cx: &mut TestAppContext) {
        let lit = Rc::new(RefCell::new(None));
        let shown = lit.clone();
        let window = harness::mount(cx, move |_, _| {
            PickList::new("types").heading("Types").item("text", "any length").item("date", "").lit(*shown.borrow()).into_any_element()
        });
        for (now, said) in [(None, "2 choices"), (Some(0), "text, any length, Types, 1 of 2"), (Some(1), "date, Types, 2 of 2")] {
            *lit.borrow_mut() = now;
            harness::look(cx, window, |window, _| assert_eq!(window.find("types-said").value(), Some(said)));
        }
    }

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
