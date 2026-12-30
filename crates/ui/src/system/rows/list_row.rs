//! ListRow: one selectable row of a list (a connection, a script, a table, a
//! palette result), board "list-rows-meta" (19 Dec 2026): an optional leading
//! mark, the title, quiet meta words after it (a `MetaLine`) and trailing
//! content at the end. It owns the height (1.625 rem), the inset, the gap and
//! the three looks of a row: at rest, hovered, and selected. A list that
//! does not have the focus shows its selection quieter (`quiet_selection`),
//! the same row with a neutral fill instead of the selection's.
//!
//! The title truncates first, then the meta; trailing content never shrinks.
//! A tree row indents by `depth` (1.375 rem a level) from the same left edge.
//! `heading` draws the title like a `SectionHeader`'s (12 px semibold) for a
//! tree's section row, which the tree needs as a row of the list's height.
//! The title is in ink; `tone` gives it a meaning (a note, a missing thing, an
//! error, a new item), `mono` sets an identifier in the code face, `after_title`
//! puts one small tag against it (an environment, "opens here"), `tooltip`
//! gives the title its full name on hover and `editing` swaps it for the
//! editor of a rename.
//!
//! A `summary` (board "dialog-fields-pages", 20 Dec 2026) puts one line of
//! words in a tone under the title, for a list whose rows say what is set
//! there (the connection dialog's pages: "Connection" over "me@db:5432/shop",
//! in danger when something is wrong). Such a row is two lines tall (it
//! grows to fit, never below the single-line height), its title and summary
//! truncate, and it takes no `meta` (the summary is its facts). Its
//! `after_title` tag stands on the title's line, and its words have all the
//! room up to the trailing content (board "start-view").
//!
//! Not here: a heading over rows (`SectionHeader`), a row that opens to more
//! (`ViewRow`, the Views menu's), a settings row (`SettingRow`), an agent's
//! event (`EventRow`), a row with a card's content of its own (a result with
//! its SQL, the Start page's open row: the screen's), what is in the trailing
//! slot (buttons, a count, a dot: the owner's), and a row's drag, drop,
//! right-click and context menu (the owner wraps the row for those).

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, AnyView, App, ClickEvent, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    div, prelude::FluentBuilder as _, rems,
};

use crate::system::{MetaLine, OnClick, Tone, words};

/// How far a tree row steps in, per level (rem): a mark column (1 rem) and
/// the gap after it, so a child's mark stands under its parent's name (board
/// "connections-rows").
const STEP: f32 = 1.375;

/// Every row's height: 26 px at the default text size.
const HEIGHT: gpui_kit::Rems = gpui_kit::Rems(1.625);

/// One row.
#[derive(IntoElement)]
pub struct ListRow {
    id: SharedString,
    title: SharedString,
    meta: Vec<SharedString>,
    summary: Option<(Tone, SharedString)>,
    leading: Option<AnyElement>,
    after_title: Option<AnyElement>,
    editing: Option<AnyElement>,
    tooltip: Option<std::rc::Rc<dyn Fn(&mut Window, &mut App) -> AnyView>>,
    trailing: Vec<AnyElement>,
    aside: Vec<AnyElement>,
    summary_action: Option<AnyElement>,
    depth: u8,
    tone: Tone,
    mono: bool,
    heading: bool,
    selected: bool,
    quiet: bool,
    on_click: Option<OnClick>,
}

impl ListRow {
    /// Every row's height, for an owner that wraps the row and must match it.
    pub const HEIGHT: gpui_kit::Rems = HEIGHT;

    /// How far a tree row steps in per level (rem), for an owner whose own
    /// line (an "Empty" note under a group) must stand where a member would.
    pub const STEP_REMS: f32 = STEP;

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
            summary: None,
            leading: None,
            after_title: None,
            editing: None,
            tooltip: None,
            trailing: Vec::new(),
            aside: Vec::new(),
            summary_action: None,
            depth: 0,
            tone: Tone::Normal,
            mono: false,
            heading: false,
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

    /// The title is a section's heading (a tree's section row): 12 px, semibold.
    pub fn heading(mut self) -> Self {
        self.heading = true;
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

    /// One line under the title saying what is set there, in a tone
    /// (`Tone::Muted` for the facts, `Tone::Danger` when something is wrong).
    /// Makes the row two lines tall; empty words draw no second line. Its id
    /// is `{id}-summary`.
    pub fn summary(mut self, tone: Tone, text: impl Into<SharedString>) -> Self {
        self.summary = Some((tone, text.into())).filter(|(_, t)| !t.is_empty());
        self
    }

    /// Content at the row's end (a count, a dot, a button). Several are
    /// placed left to right, each with an id of its own.
    pub fn trailing(mut self, content: impl IntoElement) -> Self {
        self.trailing.push(content.into_any_element());
        self
    }

    /// Quiet words at the end, before the trailing content, that give way to
    /// the title: each is shown whole or not at all, and the title is never
    /// squeezed out for them. Several stand left to right.
    pub fn aside(mut self, content: impl IntoElement) -> Self {
        self.aside.push(content.into_any_element());
        self
    }

    /// A button at the end of the summary's line, so that it takes no room
    /// from the title. Drawn only with a summary.
    pub fn summary_action(mut self, content: impl IntoElement) -> Self {
        self.summary_action = Some(content.into_any_element());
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
        let has_aside = !self.aside.is_empty();
        let two_lines = self.summary.is_some();
        let summary = self.summary.map(|(tone, text)| {
            words(text).id(SharedString::from(format!("{}-summary", self.id))).min_w_0().truncate().text_xs().text_color(tone.fg(cx))
        });
        let meta = MetaLine::new(SharedString::from(format!("{}-meta", self.id))).items(self.meta).truncate();
        h_flex()
            .id(self.id.clone())
            .test_support()
            .aria_label(self.title.clone())
            .w_full()
            .min_w_0()
            .flex_none()
            .when(!two_lines, |d| d.h(HEIGHT))
            .when(two_lines, |d| d.min_h(HEIGHT).py(rems(7. / 15.)))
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
            .map(|d| {
                let title: AnyElement = match self.editing {
                    Some(editor) => div().flex_1().min_w_0().child(editor).into_any_element(),
                    None => {
                        let title = words(self.title)
                            .id(SharedString::from(format!("{}-title", self.id)))
                            .min_w_0()
                            .truncate()
                            .text_color(title_ink)
                            .when(self.heading, |l| l.text_xs().font_weight(FontWeight::SEMIBOLD))
                            .when(self.mono, |l| l.font_family(code_face));
                        match self.tooltip {
                            Some(build) => div()
                                .id(SharedString::from(format!("{}-tip", self.id)))
                                .min_w_0()
                                .tooltip(move |window, cx| build(window, cx))
                                .child(title)
                                .into_any_element(),
                            None => title.into_any_element(),
                        }
                    }
                };
                // The tag stands against the title, on the title's own line.
                match summary {
                    Some(summary) => {
                        let first = h_flex().w_full().min_w_0().gap_1p5().items_center().child(title).children(self.after_title);
                        let second = match self.summary_action {
                            Some(action) => h_flex().w_full().min_w_0().gap_1p5().items_center().child(summary.flex_1()).child(div().flex_none().child(action)).into_any_element(),
                            None => summary.into_any_element(),
                        };
                        d.child(v_flex().flex_1().min_w_0().child(first).child(second))
                    }
                    None => d.child(title).children(self.after_title),
                }
            })
            .when(!two_lines, |d| d.child(meta))
            // The aside takes only what the title leaves (its own width
            // counts for nothing): what doesn't fit wraps to a line that is
            // not shown, the first word too, after the empty one ahead of it.
            .when(has_aside && !two_lines, |d| {
                d.child(
                    h_flex()
                        .id(SharedString::from(format!("{}-aside", self.id)))
                        .test_support()
                        .flex_1()
                        .min_w_0()
                        .h(rems(1.2))
                        .flex_wrap()
                        .content_start()
                        .justify_end()
                        .items_center()
                        .gap_x_2()
                        .overflow_hidden()
                        .child(div().w_0().h(rems(1.2)))
                        .children(self.aside),
                )
            })
            // Two lines already take all the room up to the trailing content.
            .when(has_trailing && !has_aside && !two_lines, |d| d.child(div().flex_1()))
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
            // 1.625 rem is 24.375 px at the harness's 15 px rem; the window lays out on whole device pixels (2x), so 24.5 px is the same height.
            assert!((a.size.height - HEIGHT.to_pixels(window.rem_size())).abs() <= px(0.25), "a row is 1.625 rem tall: {:?}", a.size.height);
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
    fn a_summary_makes_a_two_line_row_with_its_dot_at_the_end(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            gpui_kit::component::v_flex()
                .w(px(220.))
                .child(ListRow::new("page-a", "Connection").summary(Tone::Muted, "me@db:5432/shop").trailing(crate::system::StatusDot::accent().label("Changed").id("page-a-dot")))
                .child(ListRow::new("page-b", "Security").summary(Tone::Danger, "Key file missing").selected(true))
                .child(ListRow::new("page-c", "Agent").summary(Tone::Muted, "").meta(["Default"]))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(
                harness::labels(window),
                ["Connection", "me@db:5432/shop", "Security", "Key file missing", "Agent", "Default"],
                "the summary follows its title; empty words are no summary, so that row keeps its meta"
            );
            let (a, c) = (window.find("page-a").bounds(), window.find("page-c").bounds());
            assert!(a.size.height > c.size.height, "a summary row is taller than a one-line row");
            // Same device-pixel rounding as above: 24.5 px for 1.625 rem at a 15 px rem.
            assert!((c.size.height - HEIGHT.to_pixels(window.rem_size())).abs() <= px(0.25), "a one-line row is 1.625 rem tall: {:?}", c.size.height);
            assert!(window.find("page-a-summary").bounds().top() >= window.find("page-a-title").bounds().bottom(), "the summary is under the title");
            assert!(window.find("page-a-dot").bounds().left() > window.find("page-a-summary").bounds().left(), "the dot is at the end");
        });
    }

    #[gpui_kit::test]
    fn a_two_line_row_keeps_its_tag_by_the_title_and_its_words_reach_the_end(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            div()
                .w(px(360.))
                .child(
                    ListRow::new("two", "Shop")
                        .after_title(words("Production").id("two-env"))
                        .summary(Tone::Warning, "Nothing answers on localhost:5432. The server is probably stopped.")
                        .trailing(words("Check again").id("two-end")),
                )
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let (title, tag) = (window.find("two-title").bounds(), window.find("two-env").bounds());
            let (summary, end) = (window.find("two-summary").bounds(), window.find("two-end").bounds());
            assert!(tag.left() >= title.right() && tag.left() - title.right() <= px(8.), "the tag is against the title: {title:?} {tag:?}");
            assert!(tag.bottom() <= summary.top() + px(0.5), "the tag is on the title's line: {tag:?} {summary:?}");
            assert!(summary.right() <= end.left() && end.left() - summary.right() <= px(8.), "the second line reaches the trailing content: {summary:?} {end:?}");
        });
    }

    #[gpui_kit::test]
    fn an_aside_gives_way_and_the_title_stays(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            div()
                .w(px(220.))
                .child(
                    ListRow::new("tight", "shop-production")
                        .after_title(words("Production").id("tight-env"))
                        .aside(words("this tab").id("tight-this").flex_none())
                        .aside(words("2 tabs").id("tight-tabs").flex_none())
                        .trailing(words("×").id("tight-end")),
                )
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let row = window.find("tight").bounds();
            let (title, env, end) = (window.find("tight-title").bounds(), window.find("tight-env").bounds(), window.find("tight-end").bounds());
            assert!(title.size.width >= px(60.), "the name is there: {title:?}");
            assert!(env.left() >= title.right() && end.right() <= row.right() + px(0.5), "{env:?} {end:?} in {row:?}");
            let (tabs, aside) = (window.find("tight-tabs").bounds(), window.find("tight-aside").bounds());
            let hidden = tabs.top() >= aside.bottom() - px(0.5);
            assert!(hidden || (tabs.left() >= aside.left() - px(0.5) && tabs.right() <= aside.right() + px(0.5)), "whole or not shown: {tabs:?} in {aside:?}");
        });
    }

    #[gpui_kit::test]
    fn a_summarys_button_takes_no_room_from_the_title(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            let asks = "bastion.example.com is new: do you trust it?";
            gpui_kit::component::v_flex()
                .w(px(220.))
                .child(ListRow::new("ask", "shop-production").summary(Tone::Warning, asks).summary_action(words("Answer…").id("ask-answer")))
                .child(ListRow::new("plain", "shop-production").summary(Tone::Warning, asks))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let (title, summary, answer) = (window.find("ask-title").bounds(), window.find("ask-summary").bounds(), window.find("ask-answer").bounds());
            assert!(answer.top() >= title.bottom() - px(0.5), "on the second line: {answer:?} {title:?}");
            assert!(summary.right() <= answer.left(), "{summary:?} {answer:?}");
            assert_eq!(title.size.width, window.find("plain-title").bounds().size.width, "the button took nothing from the title");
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
