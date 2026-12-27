//! FindList: a field over a long list, in one floating panel (board
//! `details-switch`): what is typed narrows the list, the arrows move the lit
//! line, Enter takes it. Only the lines in sight are built, so a list of
//! thousands is as quick as one of ten; every line is a `ListRow`, headings
//! too (`ListRow::heading`), since they must be one height.
//!
//! The keyboard stays in the field; a screen reader hears what `said` holds
//! each time it changes.
//!
//! Not here: where it opens (the owner's popover), what matches and which line
//! is lit (the screen, which draws that line selected), the field itself, and
//! the short list under an open cell (`PickList`).

use std::ops::Range;

use gpui_kit::component::{ActiveTheme as _, ThemeStyled as _, v_flex};
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, TestSupportExt as _, UniformListScrollHandle, Window, div,
    prelude::FluentBuilder as _, uniform_list,
};

use crate::system::{ListRow, said_aloud, words};

/// Lines in sight at most.
const SHOWN: usize = 12;

type Rows = Box<dyn Fn(Range<usize>, &mut Window, &mut App) -> Vec<ListRow>>;

#[derive(IntoElement)]
pub struct FindList {
    id: SharedString,
    field: AnyElement,
    count: usize,
    rows: Rows,
    empty: SharedString,
    said: Option<SharedString>,
    scroll: Option<UniformListScrollHandle>,
}

impl FindList {
    /// `rows` builds the lines asked for, of `count`. Parts: `{id}-lines`,
    /// `{id}-empty`, `{id}-said`.
    pub fn new(id: impl Into<SharedString>, field: impl IntoElement, count: usize, rows: impl Fn(Range<usize>, &mut Window, &mut App) -> Vec<ListRow> + 'static) -> Self {
        Self { id: id.into(), field: field.into_any_element(), count, rows: Box::new(rows), empty: "Nothing found".into(), said: None, scroll: None }
    }

    /// What stands in the list's place while it has no line ("No table
    /// matches “xyz”", "Reading the tables…").
    pub fn empty(mut self, words: impl Into<SharedString>) -> Self {
        self.empty = words.into();
        self
    }

    /// The lit line and its place, for a screen reader.
    pub fn said(mut self, words: impl Into<SharedString>) -> Self {
        self.said = Some(words.into());
        self
    }

    /// The screen's handle, to bring the lit line into view.
    pub fn scroll(mut self, scroll: &UniformListScrollHandle) -> Self {
        self.scroll = Some(scroll.clone());
        self
    }
}

impl RenderOnce for FindList {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (muted, border) = (cx.theme().muted_foreground, cx.theme().border);
        let part = |what: &str| SharedString::from(format!("{}-{what}", self.id));
        let height = ListRow::HEIGHT * self.count.min(SHOWN) as f32;
        let lines = if self.count == 0 {
            div().px_3().py_2().child(words(self.empty).id(part("empty")).text_xs().text_color(muted)).into_any_element()
        } else {
            let rows = self.rows;
            let list = uniform_list(part("lines"), self.count, move |range, window, cx| rows(range, window, cx)).w_full().h(height);
            let list = list.when_some(self.scroll.as_ref(), |list, scroll| list.track_scroll(scroll));
            div().w_full().p_1().child(list).into_any_element()
        };
        v_flex()
            .id(self.id.clone())
            .test_support()
            .relative()
            .occlude()
            .w_full()
            .overflow_hidden()
            .popover_style(cx)
            .child(div().w_full().px_2().py_1().border_b_1().border_color(border).child(self.field))
            .child(lines)
            .children(self.said.map(|said| said_aloud(part("said"), said)))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    /// Of five thousand lines only those in sight are built; with none the
    /// words stand in their place.
    #[gpui_kit::test]
    fn only_the_lines_in_sight_are_built(cx: &mut TestAppContext) {
        let last = Rc::new(Cell::new(0));
        let seen = last.clone();
        let window = harness::mount(cx, move |_, _| {
            let seen = seen.clone();
            v_flex()
                .child(FindList::new("many", div().child("find"), 5000, move |range, _, _| {
                    seen.set(seen.get().max(range.end));
                    range.map(|n| ListRow::new(format!("line-{n}"), format!("table_{n}"))).collect()
                }))
                .child(FindList::new("none", div().child("find"), 0, |_, _, _| Vec::new()).empty("No table matches “x”").said("0 tables"))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert!(window.try_find("line-0").is_some());
            assert!(harness::labels(window).iter().any(|l| l == "No table matches “x”"));
            assert_eq!(window.find("none-said").value(), Some("0 tables"));
        });
        assert!(last.get() < 40, "{} lines were built", last.get());
    }
}
