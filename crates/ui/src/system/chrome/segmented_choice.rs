//! SegmentedChoice: pick one of a few options in a row, the kit's segmented
//! tab bar as Jnana draws it (board "bands-notes-segments", 19 Dec 2026): a
//! muted track with the chosen option raised on it. Options are words, an
//! icon with the words as its name (Pills | SQL), or marks before the words
//! (the connection dialog's engines, board "connection-form"). It is as wide as its
//! options; `fill()` makes it span the row, sharing the spare width. Its
//! `<id>-value` node says which option is chosen ("Grid selected, of Grid,
//! Raw"), which the kit's tab bar does not.
//!
//! One look for the dialog's forms (Engine, Environment), the table bar's
//! Pills | SQL, the filter popover's All of | Any of and the terminal's
//! Show-as bar: they differed only in size and in what they put on the
//! option.
//!
//! Not here: a row of buttons that each act (`IconButton`, the kit's
//! Button), tabs that hold pages (the kit's Tabs, the tab bar), a toggle of
//! one thing on or off (the kit's Switch).

use std::rc::Rc;

use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{Icon, Sizable as _, h_flex};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::{App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Role, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _};

type OnChange = Rc<dyn Fn(usize, &mut Window, &mut App)>;

/// One choice among a few.
#[derive(IntoElement)]
pub struct SegmentedChoice {
    id: SharedString,
    options: Vec<(SharedString, Option<Icon>, Vec<Icon>)>,
    selected: usize,
    fill: bool,
    in_row: bool,
    on_change: OnChange,
}

impl SegmentedChoice {
    /// `selected` is the index of the chosen option; `on_change` is given
    /// the index the user picked.
    pub fn new(id: impl Into<SharedString>, selected: usize, on_change: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        Self { id: id.into(), options: Vec::new(), selected, fill: false, in_row: false, on_change: Rc::new(on_change) }
    }

    /// It sits on a line of text or a 22 px row, and is no taller than it.
    pub fn in_row(mut self) -> Self {
        self.in_row = true;
        self
    }

    /// An option shown as its words.
    pub fn option(mut self, label: impl Into<SharedString>) -> Self {
        self.options.push((label.into(), None, Vec::new()));
        self
    }

    /// An option shown as its marks, then its words (two marks where one
    /// option covers two products: MySQL and MariaDB).
    pub fn marked_option(mut self, label: impl Into<SharedString>, marks: impl IntoIterator<Item = Icon>) -> Self {
        self.options.push((label.into(), None, marks.into_iter().collect()));
        self
    }

    /// An option shown as an icon; `label` is its accessible name.
    pub fn icon_option(mut self, label: impl Into<SharedString>, icon: impl Into<Icon>) -> Self {
        self.options.push((label.into(), Some(icon.into()), Vec::new()));
        self
    }

    /// Span the whole row, the options sharing the spare width (a form's
    /// half-width cell); by default as wide as the options.
    pub fn fill(mut self) -> Self {
        self.fill = true;
        self
    }
}

impl RenderOnce for SegmentedChoice {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let fill = self.fill;
        let on_change = self.on_change;
        // Which option is chosen, for assistive tech and the live tree: the
        // kit's tab bar names its options but not its selection.
        let words: Vec<SharedString> = self.options.iter().map(|(label, _, _)| label.clone()).collect();
        let said = format!("{} selected, of {}", words.get(self.selected).map(SharedString::as_ref).unwrap_or(""), words.iter().map(SharedString::as_ref).collect::<Vec<_>>().join(", "));
        let value_id = SharedString::from(format!("{}-value", self.id));
        let bar = TabBar::new(SharedString::from(self.id))
            .segmented()
            .selected_index(self.selected)
            .on_click(move |ix, window, cx| on_change(*ix, window, cx))
            .children(self.options.into_iter().map(|(label, icon, marks)| {
                let tab = Tab::new().aria_label(label.clone());
                let tab = match icon {
                    Some(icon) => tab.icon(icon),
                    None if marks.is_empty() => tab.label(label),
                    // The kit's tab draws an icon or a label, not both.
                    None => tab.child(h_flex().gap_1p5().items_center().children(marks).child(label)),
                };
                // The words never clip; a filled row shares what is left.
                if fill { tab.flex_grow_1().flex_shrink_0() } else { tab.flex_shrink_0() }
            }));
        let bar = if self.in_row { bar.xsmall() } else { bar };
        let inner = if fill { bar.w_full().into_any_element() } else { h_flex().child(bar).into_any_element() };
        div().id(value_id).test_support().role(Role::Label).aria_label(said).when(fill, |d| d.w_full()).child(inner)
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
    use gpui_kit::{AnyElement, TestAppContext};

    use super::*;
    use crate::AppIcon;
    use crate::system::harness;

    fn choice(fill: bool) -> AnyElement {
        let c = SegmentedChoice::new("choice", 1, |_, _, _| {}).option("All of").option("Any of");
        if fill { c.fill() } else { c }.into_any_element()
    }

    #[gpui_kit::test]
    fn each_option_is_named_and_a_filled_row_is_wider_than_a_fit_one(cx: &mut TestAppContext) {
        let fit = harness::mount(cx, |_, _| choice(false));
        let fit_width = harness::look(cx, fit, |window, _| {
            assert!(window.try_find_by_label("All of").is_some() && window.try_find_by_label("Any of").is_some(), "both options are named");
            window.find_by_label("Any of").bounds().right() - window.find_by_label("All of").bounds().left()
        });
        let fill = harness::mount(cx, |_, _| choice(true));
        let fill_width = harness::look(cx, fill, |window, _| window.find_by_label("Any of").bounds().right() - window.find_by_label("All of").bounds().left());
        assert!(fill_width > fit_width, "filled shares the row's spare width");
    }

    #[gpui_kit::test]
    fn a_marked_option_is_named_by_its_words_and_takes_room_for_its_marks(cx: &mut TestAppContext) {
        let plain = harness::mount(cx, |_, _| SegmentedChoice::new("plain", 0, |_, _, _| {}).option("Oracle").option("Other").into_any_element());
        let bare = harness::look(cx, plain, |window, _| window.find_by_label("Other").bounds().left() - window.find_by_label("Oracle").bounds().left());
        let marked = harness::mount(cx, |_, _| {
            SegmentedChoice::new("marked", 0, |_, _, _| {}).marked_option("Oracle", [Icon::new(AppIcon::Query)]).option("Other").into_any_element()
        });
        let with_mark = harness::look(cx, marked, |window, _| window.find_by_label("Other").bounds().left() - window.find_by_label("Oracle").bounds().left());
        assert!(with_mark > bare, "the mark has its room beside the words");
    }

    /// The tree says which option is chosen.
    #[gpui_kit::test]
    fn the_chosen_option_is_named_in_the_tree(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| choice(false));
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("choice-value").label(), Some("Any of selected, of All of, Any of"));
        });
    }

    #[gpui_kit::test]
    fn an_icon_option_is_still_named_by_its_words(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            SegmentedChoice::new("view", 0, |_, _, _| {}).icon_option("Pills", AppIcon::Filter).icon_option("SQL", AppIcon::Query).into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert!(window.try_find_by_label("Pills").is_some() && window.try_find_by_label("SQL").is_some());
        });
    }
}
