//! ColumnHeader: a result grid's column header in a table tab (phase 22,
//! DS22 part 2): the name and the type right-aligned, and the header marks
//! in a fixed 2 × 2 block at the left edge: pin and sort on the name line,
//! filter and ⌄ (the column menu) on the type line, 16 px cells at (9, 8),
//! (27, 8), (9, 25) and (27, 25).
//!
//! At rest only active marks show, in the accent, and the name turns accent
//! too; with the header hovered or focused (`revealed`) the inactive ones
//! show muted, the one under the pointer in the foreground. Marks never
//! move: a cell that has nothing to offer (a computed column's pin or
//! filter) stays empty. Each mark is a focus stop (Tab steps pin → sort →
//! filter → ⌄); Enter or Space acts on it.
//!
//! A foreign key column says where it leads on the type line, after the type
//! ("bigint → customers", board "foreign-keys"): words, not a mark, so they
//! show at rest too; in a narrow column they give way, the type does not.
//!
//! The table delegate draws it as its `render_th` with no padding of its
//! own; the kit's sort arrow is off for these columns.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Bounds, ElementId, FocusHandle, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Pixels,
    RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _, Window, canvas, div, prelude::FluentBuilder as _, rems,
};

use crate::system::words;
use crate::AppIcon;

/// How a column is sorted, as its sort mark shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SortMark {
    #[default]
    Off,
    Asc,
    Desc,
}

type Act = Rc<dyn Fn(&mut Window, &mut App)>;
type AtBounds = Rc<dyn Fn(Bounds<Pixels>, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct ColumnHeader {
    id: SharedString,
    name: SharedString,
    type_name: SharedString,
    /// Where the column leads, and the whole of it in words.
    points_to: Option<(SharedString, SharedString)>,
    pin: Option<(bool, Act)>,
    sort: Option<(SortMark, Act)>,
    filter: Option<(Option<SharedString>, Act)>,
    menu: Option<AtBounds>,
    grouped: bool,
    revealed: bool,
    menu_open: bool,
    plain: bool,
    focus: Option<FocusHandle>,
}

impl ColumnHeader {
    /// `id` is the column's own (its name), so a header keeps its state
    /// when columns move.
    pub fn new(id: impl Into<SharedString>, name: impl Into<SharedString>, type_name: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            type_name: type_name.into(),
            points_to: None,
            pin: None,
            sort: None,
            filter: None,
            menu: None,
            grouped: false,
            revealed: false,
            menu_open: false,
            plain: false,
            focus: None,
        }
    }

    /// The column is a foreign key: the table it leads to ("customers",
    /// "2 tables"), drawn after the type, and the same said in full for the
    /// tooltip ("customer_id points to customers.id").
    pub fn points_to(mut self, target: impl Into<SharedString>, said: impl Into<SharedString>) -> Self {
        self.points_to = Some((target.into(), said.into()));
        self
    }

    /// The pin mark: whether the column is pinned; a click toggles it.
    /// Left out (a computed column), its cell stays empty.
    pub fn pin(mut self, pinned: bool, on_click: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.pin = Some((pinned, Rc::new(on_click)));
        self
    }

    /// The sort mark: a click cycles ascending → descending → off.
    pub fn sort(mut self, sort: SortMark, on_click: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.sort = Some((sort, Rc::new(on_click)));
        self
    }

    /// The filter mark: the column's condition while filtered ("qty >= 2");
    /// a click opens its filter.
    pub fn filter(mut self, condition: Option<SharedString>, on_click: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.filter = Some((condition, Rc::new(on_click)));
        self
    }

    /// ⌄, the column menu: the handler gets the mark's bounds to open the
    /// menu at.
    pub fn menu(mut self, on_open: impl Fn(Bounds<Pixels>, &mut Window, &mut App) + 'static) -> Self {
        self.menu = Some(Rc::new(on_open));
        self
    }

    /// The rows are grouped by this column: its name is in the accent.
    pub fn grouped(mut self, grouped: bool) -> Self {
        self.grouped = grouped;
        self
    }

    /// The header is hovered or focused: every mark it offers shows.
    pub fn revealed(mut self, revealed: bool) -> Self {
        self.revealed = revealed;
        self
    }

    /// This column's menu is open: ⌄ shows no tooltip, which would cover
    /// the menu's first item.
    pub fn menu_open(mut self, open: bool) -> Self {
        self.menu_open = open;
        self
    }

    /// Nothing is at the grid: only the active marks are built, without
    /// their tooltips, and no ⌄. Everything keeps its place.
    pub fn plain(mut self, plain: bool) -> Self {
        self.plain = plain;
        self
    }

    /// The header's own focus (the grid sends ↑ from the first row here).
    pub fn focus(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }

    /// Whether any mark is active (the name turns accent).
    fn active(&self) -> bool {
        self.grouped
            || self.pin.as_ref().is_some_and(|(on, _)| *on)
            || self.sort.as_ref().is_some_and(|(s, _)| *s != SortMark::Off)
            || self.filter.as_ref().is_some_and(|(c, _)| c.is_some())
    }
}

/// The tooltip (and accessible name) of each mark, by state (DS22 part 2).
pub fn mark_words(column: &str) -> MarkWords<'_> {
    MarkWords(column)
}

pub struct MarkWords<'a>(&'a str);

impl MarkWords<'_> {
    pub fn pin(&self, pinned: bool) -> SharedString {
        if pinned { "Unpin column".into() } else { "Pin column".into() }
    }

    pub fn sort(&self, sort: SortMark) -> SharedString {
        match sort {
            SortMark::Off => "Sort ascending".into(),
            SortMark::Asc => "Sorted ascending · click for descending".into(),
            SortMark::Desc => "Sorted descending · click to clear".into(),
        }
    }

    pub fn filter(&self, condition: Option<&str>) -> SharedString {
        match condition {
            None => format!("Filter {}", self.0).into(),
            Some(c) => format!("Edit filter on {} · {c}", self.0).into(),
        }
    }
}

/// Design pixels as rems (Jnana's rem is 15 px), so sizes follow the
/// user's font size.
fn dp(px: f32) -> gpui_kit::Rems {
    rems(px / 15.)
}

/// One mark: a 16 px cell at `(left, top)` design px from the header's corner.
struct Mark {
    key: &'static str,
    left: f32,
    top: f32,
    icon: AppIcon,
    active: bool,
    words: SharedString,
    act: Act,
    quiet: bool,
}

fn cell(id: &SharedString, mark: Mark, shown: bool, window: &mut Window, cx: &mut App) -> AnyElement {
    let key = ElementId::NamedChild(Arc::new(ElementId::Name(id.clone())), mark.key.into());
    let focus = window.use_keyed_state(ElementId::NamedChild(Arc::new(key.clone()), "focus".into()), cx, |_, cx| cx.focus_handle()).read(cx).clone();
    let theme = cx.theme();
    let focused = focus.is_focused(window);
    // Shown when active, when the header is revealed, or while focused.
    let active = mark.active;
    let shown = shown || active || focused;
    let rest: Hsla = if active { theme.primary } else { theme.muted_foreground };
    let hover = if active { rest } else { theme.foreground };
    let (act, keyed) = (mark.act.clone(), mark.act);
    let name = mark.words.replace(" · ", ", ");
    div()
        .id(key)
        .test_support()
        .absolute()
        .left(dp(mark.left))
        .top(dp(mark.top))
        .size(dp(16.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(dp(4.))
        .track_focus(&focus)
        .tab_stop(true)
        .aria_label(SharedString::from(name))
        // Clear, never `invisible()`, which takes no press.
        .when(!shown, |d| d.opacity(0.))
        .text_color(rest)
        .cursor_pointer()
        .hover(move |s| s.text_color(hover))
        .when(focused, |d| d.border_2().border_color(theme.primary))
        .child(Icon::new(mark.icon).with_size(dp(14.).to_pixels(window.rem_size())))
        // No tooltip while its menu is open: it would cover the menu.
        .when(!mark.quiet, |d| {
            d.tooltip({
                let words = mark.words.clone();
                move |window, cx| gpui_kit::component::tooltip::Tooltip::new(words.clone()).build(window, cx)
            })
        })
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            act(window, cx)
        })
        .on_key_down(move |event, window, cx| {
            if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                cx.stop_propagation();
                keyed(window, cx);
            }
        })
        .into_any_element()
}

impl RenderOnce for ColumnHeader {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let active = self.active();
        let header_focused = self.focus.as_ref().is_some_and(|f| f.contains_focused(window, cx));
        let shown = self.revealed || header_focused;
        let words_for = mark_words(&self.name);
        let mut marks: Vec<Mark> = Vec::new();
        if let Some((pinned, act)) = self.pin.clone() {
            marks.push(Mark { key: "pin", left: 9., top: 8., icon: AppIcon::Pin, active: pinned, words: words_for.pin(pinned), act, quiet: false });
        }
        if let Some((sort, act)) = self.sort.clone() {
            let icon = match sort {
                SortMark::Off => AppIcon::SortIdle,
                SortMark::Asc => AppIcon::SortUp,
                SortMark::Desc => AppIcon::SortDown,
            };
            marks.push(Mark { key: "sort", left: 27., top: 8., icon, active: sort != SortMark::Off, words: words_for.sort(sort), act, quiet: false });
        }
        if let Some((condition, act)) = self.filter.clone() {
            let words = words_for.filter(condition.as_deref());
            marks.push(Mark { key: "filter", left: 9., top: 25., icon: AppIcon::ColumnFilter, active: condition.is_some(), words, act, quiet: false });
        }
        // ⌄ reports where it is drawn, so the menu opens under it.
        let menu_at: Rc<Cell<Bounds<Pixels>>> = window
            .use_keyed_state(ElementId::NamedChild(Arc::new(ElementId::Name(self.id.clone())), "menu-at".into()), cx, |_, _| Rc::new(Cell::new(Bounds::default())))
            .read(cx)
            .clone();
        if let Some(open) = self.menu.clone() {
            let at = menu_at.clone();
            let act: Act = Rc::new(move |window, cx| open(at.get(), window, cx));
            let quiet = self.menu_open;
            marks.push(Mark { key: "menu", left: 27., top: 25., icon: AppIcon::Expanded, active: false, words: "Column menu".into(), act, quiet });
        }
        if self.plain && !shown {
            marks.retain(|m| m.active);
            marks.iter_mut().for_each(|m| m.quiet = true);
        }
        // What shows on each line decides how far the words keep clear:
        // the name 33 / 15 / 0 px, the type 39 / 21 / 0 (DS22).
        let visible = |key: &str| marks.iter().any(|m| m.key == key && (shown || m.active));
        let name_pad = if visible("sort") { 33. } else if visible("pin") { 15. } else { 0. };
        let type_pad = if visible("menu") { 39. } else if visible("filter") { 21. } else { 0. };
        let has_menu = self.menu.is_some() && (!self.plain || shown);
        let cells: Vec<AnyElement> = marks.into_iter().map(|m| cell(&self.id, m, shown, window, cx)).collect();
        let theme = cx.theme();
        let name_color = if active { theme.primary } else { theme.foreground };
        v_flex()
            .id(SharedString::from(format!("{}-header", self.id)))
            .relative()
            .size_full()
            .pt(dp(7.))
            .px(dp(10.))
            .when_some(self.focus.as_ref(), |d, f| d.track_focus(f))
            .child(
                words(self.name.clone())
                    .id(SharedString::from(format!("{}-name", self.id)))
                    .w_full()
                    .pl(dp(name_pad))
                    .text_right()
                    .truncate()
                    .text_size(dp(13.))
                    .line_height(dp(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(name_color),
            )
            .child({
                let type_name = words(self.type_name.clone())
                    .id(SharedString::from(format!("{}-type", self.id)))
                    .font_family(theme.mono_font_family.clone())
                    .text_size(dp(11.5))
                    .line_height(dp(16.))
                    .text_color(theme.muted_foreground);
                match self.points_to {
                    None => type_name.w_full().pl(dp(type_pad)).text_right().truncate().into_any_element(),
                    Some((target, said)) => h_flex()
                        .id(SharedString::from(format!("{}-points-to", self.id)))
                        .test_support()
                        .aria_label(said.clone())
                        .w_full()
                        .min_w_0()
                        .overflow_hidden()
                        .pl(dp(type_pad))
                        .gap(dp(5.))
                        .justify_end()
                        .child(type_name.flex_none())
                        .child(
                            words(format!("→ {target}"))
                                .id(SharedString::from(format!("{}-target", self.id)))
                                .min_w_0()
                                .truncate()
                                .font_family(theme.mono_font_family.clone())
                                .text_size(dp(11.5))
                                .line_height(dp(16.))
                                .text_color(theme.foreground),
                        )
                        .when(!self.plain, |d| d.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(said.clone()).build(window, cx)))
                        .into_any_element(),
                }
            })
            .children(cells)
            .when(has_menu, |d| {
                // An empty box over ⌄'s cell that only measures it.
                let at = menu_at.clone();
                d.child(
                    div()
                        .absolute()
                        .left(dp(27.))
                        .top(dp(25.))
                        .size(dp(16.))
                        .child(canvas(move |bounds, _, _| at.set(bounds), |_, _, _, _| {}).size_full()),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
    use gpui_kit::{TestAppContext, px};

    use super::*;
    use crate::system::harness;

    fn header(revealed: bool, sort: SortMark, filter: Option<&'static str>) -> ColumnHeader {
        ColumnHeader::new("qty", "qty", "smallint")
            .pin(false, |_, _| {})
            .sort(sort, |_, _| {})
            .filter(filter.map(SharedString::from), |_, _| {})
            .menu(|_, _, _| {})
            .revealed(revealed)
    }

    #[test]
    fn each_mark_says_what_a_click_does() {
        let w = mark_words("qty");
        assert_eq!(w.pin(false), "Pin column");
        assert_eq!(w.pin(true), "Unpin column");
        assert_eq!(w.sort(SortMark::Off), "Sort ascending");
        assert_eq!(w.sort(SortMark::Asc), "Sorted ascending · click for descending");
        assert_eq!(w.sort(SortMark::Desc), "Sorted descending · click to clear");
        assert_eq!(w.filter(None), "Filter qty");
        assert_eq!(w.filter(Some("qty >= 2")), "Edit filter on qty · qty >= 2");
    }

    /// Plain, a header builds its active marks alone and no ⌄, each where it
    /// sits when live.
    #[gpui_kit::test]
    fn a_plain_header_keeps_its_active_marks_in_place(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            gpui_kit::component::h_flex()
                .child(div().w(px(120.)).h(px(52.)).child(header(false, SortMark::Asc, None)))
                .child(div().w(px(120.)).h(px(52.)).child(ColumnHeader::new("b", "qty", "smallint").sort(SortMark::Asc, |_, _| {}).menu(|_, _, _| {}).plain(true)))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let live = window.find(ElementId::NamedChild(Arc::new(ElementId::Name("qty".into())), "sort".into())).bounds();
            let plain = window.find(ElementId::NamedChild(Arc::new(ElementId::Name("b".into())), "sort".into())).bounds();
            assert_eq!(plain.origin.x - live.origin.x, px(120.));
            assert_eq!(plain.origin.y, live.origin.y);
            assert!(window.try_find(ElementId::NamedChild(Arc::new(ElementId::Name("b".into())), "menu".into())).is_none(), "no ⌄ while plain");
        });
    }

    /// A foreign key column says its type, then where it leads; narrow, the
    /// table's name gives way and the type stays whole, inside the header.
    #[gpui_kit::test]
    fn a_key_column_says_where_it_leads(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            let key = |id: &'static str| ColumnHeader::new(id, "customer_id", "bigint").points_to("customers", "customer_id points to customers.id");
            gpui_kit::component::h_flex()
                .child(div().w(px(180.)).h(px(52.)).child(key("wide")))
                .child(div().w(px(90.)).h(px(52.)).child(key("thin")))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let said = harness::labels(window);
            assert_eq!(said.iter().filter(|l| *l == "bigint").count(), 2, "{said:?}");
            assert_eq!(said.iter().filter(|l| *l == "→ customers").count(), 2, "{said:?}");
            assert_eq!(window.find("wide-points-to").label(), Some("customer_id points to customers.id"));
            let line = window.find("thin-points-to").bounds();
            let header = window.find("wide-points-to").bounds();
            assert!(line.left() >= header.right() && line.right() <= px(270.), "the thin header keeps its words inside: {line:?}");
        });
    }

    /// At rest only active marks are drawn and the name keeps clear of
    /// them; revealed, every mark shows in its fixed cell; nothing moves.
    #[gpui_kit::test]
    fn marks_show_when_active_or_revealed_and_never_move(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            gpui_kit::component::h_flex()
                .child(div().w(px(120.)).h(px(52.)).child(ColumnHeader::new("plain", "item_id", "integer").pin(false, |_, _| {}).sort(SortMark::Off, |_, _| {})))
                .child(div().w(px(120.)).h(px(52.)).child(header(false, SortMark::Asc, Some("qty >= 2"))))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            // The sorted, filtered header: its marks are named by state.
            let sort = window.find_by_label("Sorted ascending, click for descending").bounds();
            let filter = window.find_by_label("Edit filter on qty, qty >= 2").bounds();
            let menu = window.find_by_label("Column menu").bounds();
            // The plain header's idle sort mark sits in the same cell of
            // its own header: marks never move.
            let idle = window.find_by_label("Sort ascending").bounds();
            assert_eq!(sort.origin.x - idle.origin.x, px(120.));
            assert_eq!(sort.origin.y, idle.origin.y);
            // Filter below pin, ⌄ below sort.
            assert!(filter.origin.y > sort.origin.y && filter.origin.x < sort.origin.x);
            assert_eq!(menu.origin.x, sort.origin.x);
        });
    }
}
