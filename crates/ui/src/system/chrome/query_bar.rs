//! QueryBar: the query of a table tab and its controls on one line (board
//! `table-query-bar`), above the tab's output tabs, so both are there
//! whichever of Activity and the result is in front.
//!
//! In the user's order: the Views button; the query, left aligned, with all
//! the room that is left; then Filter, Limit and Run at the right end. The
//! line is always one line high.
//!
//! The query is what Run will send, read-only and in the editor's colours, cut
//! at its end (the whole of it in the tooltip). It is text, not a field: no
//! box and no caret; it can be selected and copied. What filters, sorts and
//! groups is read in it; the Filter button carries the number of conditions.
//! Run's dot is the one mark that the query has not been run.
//!
//! While the query doesn't fit, or has several lines, a button to open it lies
//! over its end under the pointer or with the keyboard on it: at rest the line
//! holds only what it is for. Opened, the whole query stands under the line,
//! which doesn't move, and the button stays to close it. A query that fits is
//! on its one line, also when it was asked to be open.
//!
//! Narrow, the query gives way first, then the words on Filter and Limit;
//! Run never.
//!
//! Not here: what a change does (the screen runs the query and writes its
//! SQL), whether the query is open (the screen keeps it), the filter popover
//! and the Views list (the screen's, given as `filter` and `views`), what else
//! is set beside the conditions (`SetLine`, in that popover), what acts on the
//! fetched rows (find, the row count, loading more, edit mode, copying and
//! exporting rows), the tables gone through (`Trail`) and the output tabs under
//! it (`ResultStrip`).

use std::rc::Rc;

use gpui_kit::base::{ElementExt as _, SelectableText, TestSupportExt as _};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, div, prelude::FluentBuilder as _, px, rems,
};

use crate::actions::{QUERY_CONTEXT, RunTableQuery, TABLE_CONTEXT};
use crate::system::chrome::room::{code_width, keep_width, last_width};
use crate::system::{IconButton, OnClick, sql_type, words};
use crate::{AppIcon, PopupTrigger as _};

/// The limit's words when there is none.
const NO_LIMIT: &str = "No limit";

/// The most an opened query takes before it scrolls (rem): seven lines.
const OPEN_MAX: f32 = 8.4;

/// Under this width (rem) Filter and Limit drop their words.
const SHORT: f32 = 36.;

type OnPick = Rc<dyn Fn(usize, &mut Window, &mut App)>;
type OnToggle = Rc<dyn Fn(bool, &mut Window, &mut App)>;
/// Builds the Filter button and its popover, without words when told so.
type Filter = Box<dyn FnOnce(bool) -> AnyElement>;

struct Limit {
    shown: Option<SharedString>,
    choices: Vec<SharedString>,
    on_pick: OnPick,
}

/// A table tab's query and its controls.
#[derive(IntoElement)]
pub struct QueryBar {
    id: SharedString,
    sql: SharedString,
    expand: Option<(bool, OnToggle)>,
    views: Option<AnyElement>,
    filter: Option<Filter>,
    limit: Option<Limit>,
    run: Option<(bool, OnClick)>,
    last_run: Option<SharedString>,
    elsewhere: Option<(SharedString, OnClick)>,
}

impl QueryBar {
    /// `sql` is what Run will send. `id` is unique per bar; its parts are
    /// named from it: `{id}-query` (the line), `{id}-sql`, `{id}-expand`,
    /// `{id}-whole` (the opened query), `{id}-elsewhere`, `{id}-show-table`,
    /// `{id}-limit`, `{id}-run`.
    pub fn new(id: impl Into<SharedString>, sql: impl Into<SharedString>) -> Self {
        Self { id: id.into(), sql: sql.into(), expand: None, views: None, filter: None, limit: None, run: None, last_run: None, elsewhere: None }
    }

    /// The query can be opened to all its lines: whether the user asked for
    /// that, and what is told when the button asks for the other (the new
    /// state). Nothing is drawn of it while the whole query stands on its one
    /// line.
    pub fn expand(mut self, open: bool, on_toggle: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.expand = Some((open, Rc::new(on_toggle)));
        self
    }

    /// The Views button at the line's start, with its list.
    pub fn views(mut self, views: impl IntoElement) -> Self {
        self.views = Some(views.into_any_element());
        self
    }

    /// The Filter button with its popover, the conditions in it. `build` is
    /// told whether there is room for the button's words; either form carries
    /// the number of conditions ([`IconButton::count`]).
    pub fn filter<E: IntoElement>(mut self, build: impl FnOnce(bool) -> E + 'static) -> Self {
        self.filter = Some(Box::new(move |short| build(short).into_any_element()));
        self
    }

    /// The row limit: what it is now (`None`: no limit), what can be chosen,
    /// and what a choice does (given its index).
    pub fn limit(mut self, shown: Option<SharedString>, choices: Vec<SharedString>, on_pick: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.limit = Some(Limit { shown, choices, on_pick: Rc::new(on_pick) });
        self
    }

    /// Run. `pending`: the query shown has not been run.
    pub fn run(mut self, pending: bool, on_run: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.run = Some((pending, Rc::new(on_run)));
        self
    }

    /// The query shown is the one last run, and `said` is how that ended
    /// ("the last run failed"): the dot says it in place of "not yet run".
    pub fn last_run(mut self, said: impl Into<SharedString>) -> Self {
        self.last_run = Some(said.into());
        self
    }

    /// The grid shows something else than the table's query ("Showing
    /// statement 2"): the line says so before the query, which stays the
    /// table's, dimmed with the controls, and offers the way back.
    pub fn elsewhere(mut self, said: impl Into<SharedString>, on_show_table: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.elsewhere = Some((said.into(), Rc::new(on_show_table)));
        self
    }
}

impl RenderOnce for QueryBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let id = self.id.clone();
        let part = |suffix: &str| SharedString::from(format!("{id}-{suffix}"));
        let dimmed = self.elsewhere.is_some();
        // SQL's size; its line is closer than a block's, 18 px at 12.5.
        let size = sql_type(cx).0;
        let line_height = px(18.).max(size * 1.44);

        let (bar_width, width) = last_width(part("width"), window, cx);
        let short = width.is_some_and(|width| width < rems(SHORT).to_pixels(window.rem_size()));

        // Is there more than the one line shows? The room is the last frame's.
        let several = self.sql.contains('\n');
        // On one line a line break reads as a space; byte for byte, so the
        // colours stay in place. The tooltip has the query itself.
        let line: SharedString = if several { self.sql.replace('\n', " ").into() } else { self.sql.clone() };
        let asked = self.expand.as_ref().is_some_and(|(open, _)| *open);
        let (kept, room) = last_width(part("room"), window, cx);
        let more = several
            || match room {
                Some(room) => code_width(&line, size, window, cx) > room,
                // Not yet drawn: as it was asked for, so nothing flashes.
                None => asked,
            };
        let open = asked && more;

        let elsewhere = self.elsewhere.map(|(said, on_show)| {
            h_flex()
                .flex_initial()
                .min_w_0()
                .overflow_hidden()
                .gap_1p5()
                .items_center()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(div().min_w_0().truncate().child(words(said).id(part("elsewhere"))))
                .child(
                    Button::new(part("show-table"))
                        .ghost()
                        .compact()
                        .flex_none()
                        .text_color(theme.link)
                        .xsmall()
                        .label("Show table")
                        .tooltip_with_action("Run the table's query", &RunTableQuery, Some(QUERY_CONTEXT))
                        .on_click(move |e, window, cx| on_show(e, window, cx)),
                )
        });

        let highlights = crate::sql_hl::highlights(&self.sql, &theme).full_styles.clone();
        let code = || div().font_family(theme.mono_font_family.clone()).text_size(size).line_height(line_height).text_color(theme.foreground);
        let tip = self.sql.clone();
        let text = code()
            .id(part("sql"))
            .test_support()
            .aria_label(self.sql.clone())
            .w_full()
            .min_w_0()
            .truncate()
            // Opened, the query to read is the one under the line.
            .when(dimmed || open, |text| text.opacity(0.5))
            .when(!open, |text| {
                text.tooltip(move |window, cx| {
                    let tip = tip.clone();
                    Tooltip::element(move |_, _| div().max_w(rems(40.)).child(tip.clone())).build(window, cx)
                })
            })
            .child(SelectableText::new(part("sql-text"), line).highlights(highlights.clone()));
        let focus = window.use_keyed_state(part("expand-focus"), cx, |_, cx| cx.focus_handle()).read(cx).clone();
        let reached = focus.contains_focused(window, cx);
        let group = part("text");
        let expand = self.expand.filter(|_| more).map(|(_, on_toggle)| {
            let (icon, label) = if open { (AppIcon::Up, "Show one line") } else { (AppIcon::Expanded, "Show the whole query") };
            div()
                .track_focus(&focus)
                .absolute()
                .right_0()
                .top_0()
                .bottom_0()
                .flex()
                .items_center()
                .pl_1()
                .bg(theme.background)
                .when(!open && !reached, |over| over.opacity(0.).group_hover(group.clone(), |over| over.opacity(1.)))
                .child(IconButton::in_bar(part("expand"), icon, label).expanded(open).on_click(move |_, window, cx| on_toggle(!open, window, cx)))
        });
        // The query's room; the button lies over its end.
        let query = h_flex()
            .group(group.clone())
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .items_center()
            .on_prepaint(keep_width(kept))
            .child(text)
            .children(expand);

        let limit = self.limit.map(|limit| {
            let shown: SharedString = limit.shown.clone().unwrap_or_else(|| NO_LIMIT.into());
            let (choices, on_pick, current) = (limit.choices, limit.on_pick, shown.clone());
            Button::new(part("limit"))
                .ghost()
                .xsmall()
                .bg(theme.muted)
                .text_color(theme.muted_foreground)
                .tooltip("Row limit")
                .accessibility_label(format!("Row limit: {shown}"))
                .child(
                    h_flex()
                        .gap_1()
                        .items_center()
                        .children((limit.shown.is_some() && !short).then_some("Limit"))
                        .child(div().font_family(theme.mono_font_family.clone()).text_color(theme.foreground).child(shown))
                        .child(Icon::new(IconName::ChevronDown).xsmall()),
                )
                .opens_a_popup()
                .dropdown_menu(move |mut menu: PopupMenu, _, _| {
                    for (ix, choice) in choices.iter().enumerate() {
                        let on_pick = on_pick.clone();
                        menu = menu.item(
                            PopupMenuItem::new(choice.clone()).checked(*choice == current).on_click(move |_, window, cx| on_pick(ix, window, cx)),
                        );
                    }
                    menu
                })
        });
        let last_run = self.last_run;
        let run = self.run.map(|(pending, on_run)| {
            let button = IconButton::in_bar(part("run"), AppIcon::Run, "Run");
            let button = match last_run {
                Some(said) => button.dot_says(said),
                None => button,
            };
            button
                .primary()
                // The dot adds ", not yet run" to the button's words.
                .dot(pending)
                .shortcut(Box::new(RunTableQuery), Some(TABLE_CONTEXT))
                .on_click(move |e, window, cx| on_run(e, window, cx))
        });
        let control = |control: AnyElement| div().flex_none().when(dimmed, |c| c.opacity(0.5)).child(control);
        let filter = self.filter.map(|build| control(build(short)));
        let line = h_flex()
            .id(part("query"))
            .test_support()
            .w_full()
            // With the block's hairline under it, the height of every bar.
            .h(crate::BAR_HEIGHT - px(1.))
            .gap_1p5()
            .pl_2()
            .pr(rems(0.4))
            .items_center()
            .on_prepaint(keep_width(bar_width))
            .children(self.views.map(control))
            .children(elsewhere)
            .child(query)
            .children(filter)
            .children(limit.map(|limit| control(limit.into_any_element())))
            .children(run.map(|run| div().flex_none().child(run)));
        // Under the query's start: past the line's inset and the Views button.
        let whole = open.then(|| {
            code()
                .id(part("whole"))
                .test_support()
                .w_full()
                .max_h(rems(OPEN_MAX))
                .overflow_y_scroll()
                .pl(rems(2.475))
                .pr_3()
                .pb_1p5()
                .child(SelectableText::new(part("whole-text"), self.sql.clone()).highlights(highlights))
        });

        v_flex()
            .id(id.clone())
            .test_support()
            .flex_none()
            .w_full()
            // The one line that parts the table's query from its rows.
            .border_b_1()
            .border_color(theme.border)
            .child(line)
            .children(whole)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{Bounds, Pixels, TestAppContext, px};

    use super::*;
    use crate::system::harness;

    const SHORT_SQL: &str = "SELECT * FROM public.orders LIMIT 500;";
    const LONG: &str = "SELECT * FROM public.orders WHERE status = 'held' AND total > 100 AND region = 'north' AND channel = 'web' AND placed_at >= '2026-01-01' ORDER BY placed_at DESC LIMIT 500;";

    /// A whole bar, its Filter saying two conditions.
    fn bar(id: &'static str, sql: &'static str) -> QueryBar {
        QueryBar::new(id, sql)
            .views(IconButton::in_bar(format!("{id}-views"), AppIcon::History, "Views"))
            .filter(move |short| {
                let name = format!("{id}-filter");
                let button = if short { IconButton::in_bar(name, AppIcon::Filter, "Filter") } else { IconButton::labelled(name, AppIcon::Filter, "Filter") };
                button.count(2)
            })
            .limit(Some("500".into()), vec!["500".into(), NO_LIMIT.into()], |_, _, _| {})
            .run(false, |_, _, _| {})
    }

    fn at(window: &Window, bar: &str, part: &str) -> Bounds<Pixels> {
        window.find(SharedString::from(format!("{bar}-{part}"))).bounds()
    }

    /// The first frame says the widths; the next is drawn for them.
    fn settle(cx: &mut TestAppContext, window: gpui_kit::AnyWindowHandle) {
        for _ in 0..3 {
            harness::look(cx, window, |_, _| {});
        }
    }

    /// The query is shown whole to a screen reader; Run says "not yet run"
    /// and takes its click.
    #[gpui_kit::test]
    fn it_shows_the_query_and_acts(cx: &mut TestAppContext) {
        let runs = Rc::new(Cell::new(0));
        let r = runs.clone();
        let window = harness::mount_sized(cx, 800., 300., move |_, _| {
            let r = r.clone();
            v_flex()
                .child(bar("set", LONG).run(true, move |_, _, _| r.set(r.get() + 1)))
                .child(QueryBar::new("none", SHORT_SQL).limit(None, Vec::new(), |_, _, _| {}).run(false, |_, _, _| {}))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("set-sql").label(), Some(LONG));
            assert_eq!(window.find("set-run").label(), Some("Run, not yet run"));
            assert_eq!(window.find("none-run").label(), Some("Run"));
            assert_eq!(window.find("set-limit").label(), Some("Row limit: 500"));
            assert_eq!(window.find("none-limit").label(), Some("Row limit: No limit"));
            assert!(window.try_find("set-expand").is_none(), "nothing to open it with");
        });
        harness::act(cx, window, |window, cx| window.click("set-run", cx));
        assert_eq!(runs.get(), 1);
    }

    /// Views, the query, Filter, Limit, Run: in that order on one line, the
    /// last three at its right end however short the query is.
    #[gpui_kit::test]
    fn everything_stands_on_one_line_in_its_order(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 900., 300., |_, _| v_flex().child(bar("short", SHORT_SQL)).child(bar("long", LONG)).into_any_element());
        settle(cx, window);
        harness::look(cx, window, |window, _| {
            for id in ["short", "long"] {
                let line = at(window, id, "query");
                assert_eq!(window.find(SharedString::from(id)).bounds().size.height, crate::BAR_HEIGHT, "{id}: a bar like the others");
                let parts = ["views", "sql", "filter", "limit", "run"].map(|part| at(window, id, part));
                assert!(parts.windows(2).all(|two| two[0].right() <= two[1].left()), "{id}: {parts:?}");
                assert!(parts.iter().all(|p| p.top() >= line.top() && p.bottom() <= line.bottom()), "{id}: one line");
                assert!(line.right() - parts[4].right() < px(12.), "{id}: Run at the end");
            }
            assert_eq!(at(window, "short", "filter").left(), at(window, "long", "filter").left());
        });
    }

    /// Opened, the query stands under a line that doesn't change; the button
    /// asks for the other state.
    #[gpui_kit::test]
    fn an_opened_query_stands_under_its_line(cx: &mut TestAppContext) {
        let asked = Rc::new(Cell::new(false));
        let seen = asked.clone();
        let window = harness::mount_sized(cx, 600., 400., move |_, _| {
            let seen = seen.clone();
            v_flex()
                .child(bar("shut", LONG).expand(false, move |open, _, _| seen.set(open)))
                .child(bar("open", LONG).expand(true, |_, _, _| {}))
                .into_any_element()
        });
        settle(cx, window);
        harness::look(cx, window, |window, _| {
            assert_eq!(at(window, "open", "query").size, at(window, "shut", "query").size);
            assert!(at(window, "open", "whole").top() >= at(window, "open", "query").bottom());
            assert!(window.try_find("shut-whole").is_none());
            assert_eq!(window.find("shut-expand").expanded(), Some(false));
            assert_eq!(window.find("open-expand").expanded(), Some(true));
        });
        harness::act(cx, window, |window, cx| window.click("shut-expand", cx));
        assert!(asked.get());
    }

    /// A query that stands whole on its line has no button and is not open,
    /// whatever was asked; a cut one or one of several lines has it, and the
    /// query stands where it stood.
    #[gpui_kit::test]
    fn the_button_is_there_only_while_there_is_more_to_show(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 900., 400., |_, _| {
            v_flex()
                .child(bar("fits", SHORT_SQL).expand(false, |_, _, _| {}))
                .child(bar("fits-open", SHORT_SQL).expand(true, |_, _, _| {}))
                .child(bar("cut", LONG).expand(false, |_, _, _| {}))
                .child(bar("lines", "SELECT *\nFROM public.orders;").expand(false, |_, _, _| {}))
                .into_any_element()
        });
        settle(cx, window);
        harness::look(cx, window, |window, _| {
            assert!(window.try_find("fits-expand").is_none(), "nothing to open");
            assert!(window.try_find("fits-open-expand").is_none() && window.try_find("fits-open-whole").is_none(), "it closed by itself");
            for id in ["cut", "lines"] {
                assert_eq!(window.find(SharedString::from(format!("{id}-expand"))).expanded(), Some(false), "{id}");
                assert_eq!(at(window, id, "sql").left(), at(window, "fits", "sql").left(), "{id}: the query stays");
                assert_eq!(at(window, id, "sql").size.width, at(window, "fits", "sql").size.width, "{id}: the button takes no room");
            }
        });
    }

    /// Narrow: the query gives way, then the words on Filter and Limit; all
    /// of them and Run stay inside.
    #[gpui_kit::test]
    fn the_query_gives_way_then_the_words(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 1000., 300., |_, _| {
            v_flex()
                .child(div().w(px(900.)).child(bar("wide", LONG)))
                .child(div().w(px(600.)).child(bar("less", LONG)))
                .child(div().w(px(300.)).child(bar("narrow", LONG)))
                .into_any_element()
        });
        settle(cx, window);
        harness::look(cx, window, |window, _| {
            let width = |id: &str, part: &str| at(window, id, part).size.width;
            assert!(width("less", "sql") < width("wide", "sql"));
            assert_eq!(width("less", "filter"), width("wide", "filter"), "the words are still there");
            assert!(width("narrow", "filter") < width("wide", "filter") && width("narrow", "limit") < width("wide", "limit"));
            assert!(width("narrow", "sql") > px(0.));
            assert_eq!(width("narrow", "run"), width("wide", "run"));
            assert!(at(window, "narrow", "run").right() <= at(window, "narrow", "query").right());
        });
    }

    /// While the grid shows something else, the line says so and offers the
    /// way back.
    #[gpui_kit::test]
    fn elsewhere_is_said_before_the_query(cx: &mut TestAppContext) {
        let shown = Rc::new(Cell::new(0));
        let seen = shown.clone();
        let window = harness::mount_sized(cx, 800., 300., move |_, _| {
            let seen = seen.clone();
            bar("else", SHORT_SQL).elsewhere("Showing statement 2", move |_, _, _| seen.set(seen.get() + 1)).into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("else-sql").label(), Some(SHORT_SQL), "the query stays the table's");
            assert!(harness::labels(window).iter().any(|l| l == "Showing statement 2"));
            assert!(at(window, "else", "show-table").right() <= at(window, "else", "sql").left());
        });
        harness::act(cx, window, |window, cx| window.click("else-show-table", cx));
        assert_eq!(shown.get(), 1);
    }
}
