//! ListRow: one selectable row of a list (a connection, a script, a table, a
//! palette result), board "list-rows-meta" (19 Dec 2026): an optional leading
//! mark, the title, quiet meta words after it (a `MetaLine`) and trailing
//! content at the end. It owns the height (1.625 rem), the inset, the gap and
//! the three looks of a row: at rest, hovered, and selected. A list that
//! does not have the focus shows its selection quieter (`quiet_selection`),
//! the same row with a neutral fill instead of the selection's.
//!
//! The title truncates first, then the meta; trailing content never shrinks.
//! A tree row indents by `depth` (1 rem a level) from the same left edge.
//! The title is in ink; `tone` gives it a meaning (a note, a missing thing, an
//! error, a new item), `mono` sets an identifier in the code face, `after_title`
//! puts one small tag against it (an environment, "opens here"), `tooltip`
//! gives the title its full name on hover and `editing` swaps it for the
//! editor of a rename.
//!
//! Not here: a heading over rows (`SectionHeader`), a row that opens to more
//! (`ViewRow`, the Views menu's), a settings row (`SettingRow`), an agent's
//! event (`EventRow`), a row with two lines of its own (the screen's), what
//! is in the trailing slot (buttons, a count, a dot: the owner's), and a row's
//! drag, drop, right-click and context menu (the owner wraps the row for those).

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::{
    AnyElement, AnyView, App, ClickEvent, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    div, prelude::FluentBuilder as _, rems,
};

use crate::system::{MetaLine, OnClick, Tone, words};

/// How far a tree row steps in, per level (rem).
const STEP: f32 = 1.0;

/// Every row's height: 26 px at the default text size.
const HEIGHT: gpui_kit::Rems = gpui_kit::Rems(1.625);

/// One row.
#[derive(IntoElement)]
pub struct ListRow {
    id: SharedString,
    title: SharedString,
    meta: Vec<SharedString>,
    leading: Option<AnyElement>,
    after_title: Option<AnyElement>,
    editing: Option<AnyElement>,
    tooltip: Option<std::rc::Rc<dyn Fn(&mut Window, &mut App) -> AnyView>>,
    trailing: Vec<AnyElement>,
    depth: u8,
    tone: Tone,
    mono: bool,
    selected: bool,
    quiet: bool,
    on_click: Option<OnClick>,
}

impl ListRow {
    /// Every row's height, for an owner that wraps the row and must match it.
    pub const HEIGHT: gpui_kit::Rems = HEIGHT;

    /// What the kit's `Tree` and `List` ask a row to be: their own list item,
    /// bare (no padding, the row's height and corners), to hold one `ListRow`
    /// as its only child. It keeps the id the tree's clicks and the tests find
    /// the row by, and takes the owner's group, hover and drag; the `ListRow`
    /// inside draws the row. Give the row an id of its own.
    pub fn shell(id: impl Into<gpui_kit::ElementId>, cx: &App) -> gpui_kit::component::list::ListItem {
        gpui_kit::component::list::ListItem::new(id).h(HEIGHT).p_0().rounded(cx.theme().radius)
    }

    /// `id` is unique per row: the row, its title (`{id}-title`) and its meta
    /// (`{id}-meta`) are named from it.
    pub fn new(id: impl Into<SharedString>, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            meta: Vec::new(),
            leading: None,
            after_title: None,
            editing: None,
            tooltip: None,
            trailing: Vec::new(),
            depth: 0,
            tone: Tone::Normal,
            mono: false,
            selected: false,
            quiet: false,
            on_click: None,
        }
    }

    /// What the title means: muted for a thing that is absent or only a note,
    /// danger for an error, agent for a new item. Plain ink by default.
    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }

    /// The title is an identifier (a host, a schema): in the code face.
    pub fn mono(mut self) -> Self {
        self.mono = true;
        self
    }

    /// A tooltip on the title (the full name, where it is). Built the way the
    /// kit builds one: `Tooltip::new(text).build(window, cx)`.
    pub fn tooltip(mut self, build: impl Fn(&mut Window, &mut App) -> AnyView + 'static) -> Self {
        self.tooltip = Some(std::rc::Rc::new(build));
        self
    }

    /// One small tag right after the title (an environment, "opens here").
    pub fn after_title(mut self, tag: impl IntoElement) -> Self {
        self.after_title = Some(tag.into_any_element());
        self
    }

    /// The editor of a rename, in the title's place (the title stays the
    /// row's accessible name).
    pub fn editing(mut self, editor: impl IntoElement) -> Self {
        self.editing = Some(editor.into_any_element());
        self
    }

    /// The row the list's selection is on.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// The selection drawn quieter, because the list is not the one in
    /// focus. Only meaningful with `selected(true)`.
    pub fn quiet_selection(mut self) -> Self {
        self.quiet = true;
        self
    }

    /// A mark before the title (an engine, a chevron, an icon).
    pub fn leading(mut self, mark: impl IntoElement) -> Self {
        self.leading = Some(mark.into_any_element());
        self
    }

    /// Quiet words after the title: parts joined by " · ", empty ones skipped.
    pub fn meta<S: Into<SharedString>>(mut self, parts: impl IntoIterator<Item = S>) -> Self {
        self.meta = parts.into_iter().map(Into::into).collect();
        self
    }

    /// Content at the row's end (a count, a dot, a button). Several are
    /// placed left to right, each with an id of its own.
    pub fn trailing(mut self, content: impl IntoElement) -> Self {
        self.trailing.push(content.into_any_element());
        self
    }

    /// How many levels the row is inside (a tree).
    pub fn depth(mut self, depth: u8) -> Self {
        self.depth = depth;
        self
    }

    /// The row was clicked.
    pub fn on_click(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(std::rc::Rc::new(handler));
        self
    }
}

impl RenderOnce for ListRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (radius, ink, active, quiet, hover) = (theme.radius, theme.foreground, theme.list_active, theme.secondary_active, theme.list_hover);
        let (title_ink, code_face) = (self.tone.fg(cx), theme.mono_font_family.clone());
        let fill = match (self.selected, self.quiet) {
            (true, false) => Some(active),
            (true, true) => Some(quiet),
            _ => None,
        };
        let has_trailing = !self.trailing.is_empty();
        let meta = MetaLine::new(SharedString::from(format!("{}-meta", self.id))).items(self.meta).truncate();
        h_flex()
            .id(self.id.clone())
            .test_support()
            .aria_label(self.title.clone())
            .w_full()
            .min_w_0()
            .flex_none()
            .h(HEIGHT)
            .pl(rems(0.5 + STEP * f32::from(self.depth)))
            .pr(rems(0.5))
            .gap_1p5()
            .items_center()
            .rounded(radius)
            .text_sm()
            .text_color(ink)
            .when_some(fill, |d, fill| d.bg(fill))
            .when(!self.selected, |d| d.hover(move |s| s.bg(hover)))
            .when_some(self.on_click, |d, f| d.cursor_pointer().on_click(move |e, w, cx| f(e, w, cx)))
            .children(self.leading)
            .map(|d| match self.editing {
                Some(editor) => d.child(div().flex_1().min_w_0().child(editor)),
                None => {
                    let title = words(self.title)
                        .id(SharedString::from(format!("{}-title", self.id)))
                        .min_w_0()
                        .truncate()
                        .text_color(title_ink)
                        .when(self.mono, |l| l.font_family(code_face));
                    match self.tooltip {
                        Some(build) => d.child(
                            div().id(SharedString::from(format!("{}-tip", self.id))).min_w_0().tooltip(move |window, cx| build(window, cx)).child(title),
                        ),
                        None => d.child(title),
                    }
                }
            })
            .children(self.after_title)
            .child(meta)
            .when(has_trailing, |d| d.child(div().flex_1()))
            .when(has_trailing, |d| d.child(h_flex().flex_none().gap_1().items_center().children(self.trailing)))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{TestAppContext, px};

    use super::*;
    use crate::system::harness;

    #[gpui_kit::test]
    fn every_row_is_the_same_height_and_says_its_title_then_its_meta(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            gpui_kit::component::v_flex()
                .w(px(360.))
                .child(ListRow::new("row-a", "shop-pg").meta(["Postgres", "localhost:5432"]))
                .child(ListRow::new("row-b", "shop-maria").selected(true).trailing(words("3").id("row-b-count")))
                .child(ListRow::new("row-c", "reports").selected(true).quiet_selection().meta(["", ""]).depth(1))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(harness::labels(window), ["shop-pg", "Postgres · localhost:5432", "shop-maria", "3", "reports"], "an all-empty meta draws nothing");
            let (a, b, c) = (window.find("row-a").bounds(), window.find("row-b").bounds(), window.find("row-c").bounds());
            assert_eq!(a.size.height, b.size.height);
            assert_eq!(b.size.height, c.size.height);
            assert_eq!(a.size.height, HEIGHT.to_pixels(window.rem_size()));
            assert!(window.find("row-b-count").bounds().right() > window.find("row-b-title").bounds().right(), "trailing content is at the end");
            assert!(window.find("row-c-title").bounds().left() > window.find("row-a-title").bounds().left(), "a deeper row steps in");
        });
    }

    #[gpui_kit::test]
    fn a_tag_follows_the_title_and_an_editor_takes_its_place(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            gpui_kit::component::v_flex()
                .w(px(360.))
                .child(ListRow::new("row-tag", "shop-pg").tone(Tone::Muted).mono().after_title(words("prod").id("row-tag-env")).meta(["Postgres"]))
                .child(ListRow::new("row-edit", "reports").editing(words("renaming").id("row-edit-input")))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(harness::labels(window), ["shop-pg", "prod", "Postgres", "renaming"], "the editor replaces the title's words");
            assert!(window.find("row-tag-env").bounds().left() >= window.find("row-tag-title").bounds().right(), "the tag follows the title");
            assert!(window.find("row-tag-meta").bounds().left() >= window.find("row-tag-env").bounds().right(), "the meta follows the tag");
            assert_eq!(window.find("row-tag").bounds().size.height, window.find("row-edit").bounds().size.height);
        });
    }

    #[gpui_kit::test]
    fn a_click_reaches_the_owner(cx: &mut TestAppContext) {
        let clicks = Rc::new(Cell::new(0));
        let seen = clicks.clone();
        let window = harness::mount(cx, move |_, _| {
            let seen = seen.clone();
            ListRow::new("row-click", "shop-pg").on_click(move |_, _, _| seen.set(seen.get() + 1)).into_any_element()
        });
        harness::look(cx, window, |_, _| {});
        harness::act(cx, window, |window, cx| window.click("row-click", cx));
        assert_eq!(clicks.get(), 1);
    }
}
