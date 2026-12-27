//! DraftTitle: the name of what a draft is about and the comment on it, where
//! a page has its title (board `edit-schema`, phase 35). Both are cells like
//! those under it: they show it under the pointer, open in place, and are
//! dashed while the server still has another one.
//!
//! Not here: what stands before the name (the page's path), the definition
//! under it (`DraftSheet`), the open field itself (given, in an `OpenCell`).

use std::rc::Rc;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use gpui_kit::{
    AnyElement, App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, TestSupportExt as _, Window, div, prelude::FluentBuilder as _, rems,
};

use crate::AppIcon;
use crate::system::{DraftCell, EditLook, words};

type OnCell = Rc<dyn Fn(usize, usize, &mut Window, &mut App)>;

/// What a cell takes while it is typed into, in rem.
const OPEN: [f32; 2] = [14., 26.];

#[derive(IntoElement)]
pub struct DraftTitle {
    id: SharedString,
    cells: [DraftCell; 2],
    selected: Option<usize>,
    open: Option<(usize, AnyElement)>,
    on_cell: Option<OnCell>,
}

impl DraftTitle {
    /// The name is cell 0, the comment 1. Parts: `{id}-0`, `{id}-1`.
    pub fn new(id: impl Into<SharedString>, name: DraftCell, comment: DraftCell) -> Self {
        Self { id: id.into(), cells: [name, comment], selected: None, open: None, on_cell: None }
    }

    /// The cell the keyboard is on.
    pub fn selected(mut self, cell: usize) -> Self {
        self.selected = Some(cell);
        self
    }

    /// The cell being typed into, drawn by `field` (an `OpenCell`).
    pub fn open(mut self, cell: usize, field: impl IntoElement) -> Self {
        self.open = Some((cell, field.into_any_element()));
        self
    }

    /// A cell was pressed, and how many times.
    pub fn on_cell(mut self, handler: impl Fn(usize, usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_cell = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for DraftTitle {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (id, on_cell, mut open) = (self.id, self.on_cell, self.open);
        let cells: Vec<AnyElement> = self
            .cells
            .into_iter()
            .enumerate()
            .map(|(at, cell)| {
                let field = open.take_if(|(open, _)| *open == at).map(|(_, field)| field);
                let (selected, on_cell, shown, hover) = (self.selected == Some(at), on_cell.clone(), cell.shown(), theme.table_hover);
                let look = cell.is_changed().then_some(EditLook::NotRun);
                let quiet = at == 1 || cell.is_quiet();
                h_flex()
                    .id(SharedString::from(format!("{id}-{at}")))
                    .test_support()
                    .role(Role::Button)
                    .aria_label(cell.said(["Name", "Comment"][at]))
                    .aria_selected(selected)
                    .relative()
                    .h(rems(2.1333))
                    .px_2()
                    .gap_1p5()
                    .items_center()
                    // The comment gives way before the name does.
                    .map(|c| if field.is_some() { c.flex_none().w(rems(OPEN[at])) } else if at == 0 { c.flex_none() } else { c.min_w_0() })
                    .when_some(on_cell, |c, on_cell| {
                        c.cursor_pointer().hover(move |c| c.bg(hover)).on_click(move |event, window, cx| on_cell(at, event.click_count(), window, cx))
                    })
                    .when(at == 1 && field.is_none() && !cell.is_quiet(), |c| {
                        let shown = shown.clone();
                        c.tooltip(move |window, cx| Tooltip::new(shown.clone()).build(window, cx))
                    })
                    .children(look.and_then(|look| look.wash(cx)))
                    .when(selected, |c| c.child(div().absolute().inset_0().bg(theme.tokens.table_active).border_1().border_color(theme.table_active_border)))
                    .when(quiet, |c| c.text_color(theme.muted_foreground))
                    // The page's title: nothing else on it is as big.
                    .when(at == 0, |c| c.text_lg().font_weight(FontWeight::SEMIBOLD))
                    .child(div().min_w_0().truncate().when(field.is_some(), |v| v.invisible()).child(words(shown).id("value")))
                    .children(cell.is_changed().then(|| div().flex_none().text_color(theme.warning).child(Icon::new(AppIcon::Write).xsmall())))
                    .children(field.map(|field| div().absolute().inset_0().child(field)))
                    .into_any_element()
            })
            .collect();
        h_flex().id(id.clone()).test_support().min_w_0().gap_1().items_center().text_sm().children(cells)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    /// Both say what they are, hold and held, and are told apart by a press;
    /// the open one has its field in its place.
    #[gpui_kit::test]
    fn the_name_and_the_comment_are_cells(cx: &mut TestAppContext) {
        let pressed = Rc::new(RefCell::new(Vec::new()));
        let seen = pressed.clone();
        let window = harness::mount_sized(cx, 700., 100., move |_, _| {
            let seen = seen.clone();
            DraftTitle::new("title", DraftCell::text("purchases").was("orders"), DraftCell::quiet("Add a comment"))
                .selected(1)
                .open(1, div().id("field").test_support().size_full())
                .on_cell(move |cell, times, _, _| seen.borrow_mut().push((cell, times)))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("title-0").label(), Some("Name: purchases, was orders"));
            assert_eq!(window.find("title-1").selected(), Some(true));
            assert_eq!(window.find("field").bounds().origin, window.find("title-1").bounds().origin);
        });
        harness::act(cx, window, |window, cx| window.click("title-0", cx));
        assert_eq!(*pressed.borrow(), [(0, 1)]);
    }
}
