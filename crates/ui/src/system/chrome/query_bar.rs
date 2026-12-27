//! QueryBar: the query of a table tab and its controls (board
//! `table-query-bar`), above the tab's output tabs, so both are there
//! whichever of Activity and the result is in front.
//!
//! The query line shows, read-only and in the editor's colours, what Run will
//! send: one line cut at its end (the whole of it in the tooltip), or all of
//! its lines when opened, then Copy query. It is text, not a field: no box and
//! no caret; it can be selected. Under it, the controls: the Views button, the
//! conditions as chips, Filter, Limit, Clear all, then Run with its "not yet
//! run" dot, the one mark that the query has not been run.
//!
//! The button that opens the query is there only while there is something to
//! open: the query has several lines, or its one line is longer than the room
//! for it. It stands between the query and Copy, so neither the query's left
//! edge nor Copy moves as it comes and goes. The room is measured with the
//! button's place in it, so its coming can't make the query fit or not fit.
//! A query that fits is on its one line, also when it was asked to be open.
//!
//! While there are many conditions for the width, the chips give way: Filter,
//! Limit, Clear all and Run stay whole.
//!
//! Not here: what a change does (the screen runs the query and writes its
//! SQL), whether the query line is open (the screen keeps it), the filter
//! popover and the Views list (the screen's, given as `add` and `views`), what
//! acts on the fetched rows (find, the row count, loading more, edit mode,
//! copying and exporting rows), and the output tabs under it (`ResultStrip`).

use std::rc::Rc;

use gpui_kit::base::{ElementExt as _, SelectableText, TestSupportExt as _};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, ClipboardItem, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, px, rems,
};

use crate::actions::{QUERY_CONTEXT, RunTableQuery, TABLE_CONTEXT};
use crate::system::chrome::room::{code_width, keep_width, last_width};
use crate::system::{Chip, IconButton, OnClick, sql_type, words};
use crate::{AppIcon, PopupTrigger as _, Shortcut};

/// The limit's words when there is none.
const NO_LIMIT: &str = "No limit";

/// The most an opened query takes before it scrolls (rem): seven lines.
const OPEN_MAX: f32 = 8.4;

type OnPick = Rc<dyn Fn(usize, &mut Window, &mut App)>;
type OnToggle = Rc<dyn Fn(bool, &mut Window, &mut App)>;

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
    conditions: Vec<Chip>,
    add: Option<AnyElement>,
    limit: Option<Limit>,
    on_clear: Option<OnClick>,
    run: Option<(bool, OnClick)>,
    last_run: Option<SharedString>,
    elsewhere: Option<(SharedString, OnClick)>,
}

impl QueryBar {
    /// `sql` is what Run will send. `id` is unique per bar; its parts are
    /// named from it: `{id}-query` (the line), `{id}-sql`, `{id}-expand`,
    /// `{id}-copy`, `{id}-elsewhere`, `{id}-show-table`, `{id}-controls` (the
    /// row), `{id}-limit`, `{id}-clear`, `{id}-run`.
    pub fn new(id: impl Into<SharedString>, sql: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            sql: sql.into(),
            expand: None,
            views: None,
            conditions: Vec::new(),
            add: None,
            limit: None,
            on_clear: None,
            run: None,
            last_run: None,
            elsewhere: None,
        }
    }

    /// The query can be opened to all its lines: whether the user asked for
    /// that, and what is told when the button asks for the other (the new
    /// state). Nothing is drawn of it while the whole query stands on its one
    /// line.
    pub fn expand(mut self, open: bool, on_toggle: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.expand = Some((open, Rc::new(on_toggle)));
        self
    }

    /// The Views button at the controls' start, with its list.
    pub fn views(mut self, views: impl IntoElement) -> Self {
        self.views = Some(views.into_any_element());
        self
    }

    /// One condition: a filter, the sort, the grouping, hidden columns.
    pub fn condition(mut self, chip: Chip) -> Self {
        self.conditions.push(chip);
        self
    }

    /// "Filter", after the conditions: the screen's popover trigger.
    pub fn add(mut self, add: impl IntoElement) -> Self {
        self.add = Some(add.into_any_element());
        self
    }

    /// The row limit: what it is now (`None`: no limit), what can be chosen,
    /// and what a choice does (given its index).
    pub fn limit(mut self, shown: Option<SharedString>, choices: Vec<SharedString>, on_pick: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.limit = Some(Limit { shown, choices, on_pick: Rc::new(on_pick) });
        self
    }

    /// Clear all, while there is something to clear.
    pub fn on_clear(mut self, on_clear: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_clear = Some(Rc::new(on_clear));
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
    /// statement 2"): the query line says so before the query, which stays
    /// the table's, dimmed with the controls, and offers the way back.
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

        // Is there more than the one line shows? The room is the last frame's.
        let several = self.sql.contains('\n');
        // On one line a line break reads as a space; byte for byte, so the
        // colours stay in place. The tooltip and Copy have the query itself.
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
                .flex_none()
                .gap_1p5()
                .items_center()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(words(said).id(part("elsewhere")))
                .child("·")
                .child(
                    Button::new(part("show-table"))
                        .ghost()
                        .compact()
                        .text_color(theme.primary)
                        .xsmall()
                        .label("Show table")
                        .on_click(move |e, window, cx| on_show(e, window, cx)),
                )
                .child(Shortcut::new(Box::new(RunTableQuery), Some(QUERY_CONTEXT)))
        });

        let highlights = crate::sql_hl::highlights(&self.sql, &theme).full_styles.clone();
        let (tip, copy) = (self.sql.clone(), self.sql.clone());
        let text = div()
            .id(part("sql"))
            .test_support()
            .aria_label(self.sql.clone())
            .flex_1()
            .min_w_0()
            .font_family(theme.mono_font_family.clone())
            .text_size(size)
            .line_height(px(18.).max(size * 1.44))
            .text_color(theme.foreground)
            .when(dimmed, |d| d.opacity(0.5))
            .when(open, |d| d.max_h(rems(OPEN_MAX)).overflow_y_scroll())
            .when(!open, |d| {
                d.truncate().tooltip(move |window, cx| {
                    let tip = tip.clone();
                    Tooltip::element(move |_, _| div().max_w(rems(40.)).child(tip.clone())).build(window, cx)
                })
            })
            .child(SelectableText::new(part("sql-text"), if open { self.sql.clone() } else { line }).highlights(highlights));
        let expand = self.expand.filter(|_| more).map(|(_, on_toggle)| {
            let (icon, label) = if open { (AppIcon::Up, "Show one line") } else { (AppIcon::Expanded, "Show the whole query") };
            IconButton::in_bar_end(part("expand"), icon, label).expanded(open).on_click(move |_, window, cx| on_toggle(!open, window, cx))
        });
        let query = h_flex()
            .id(part("query"))
            .test_support()
            .w_full()
            .gap_1()
            .pl_3()
            .pr(rems(0.4))
            .when(open, |line| line.items_start().py_1())
            .when(!open, |line| line.items_center())
            .when(!open, |line| line.pt_0p5())
            .children(elsewhere)
            // The query's room, the button's place in it.
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1p5()
                    .when(open, |room| room.items_start())
                    .when(!open, |room| room.items_center())
                    .on_prepaint(keep_width(kept))
                    .child(text)
                    .children(expand),
            )
            .child(
                IconButton::in_bar_end(part("copy"), AppIcon::Copy, "Copy query")
                    .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy.to_string()))),
            );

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
                        .children(limit.shown.is_some().then_some("Limit"))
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
        let clear = self.on_clear.map(|on_clear| {
            Button::new(part("clear"))
                .ghost()
                .xsmall()
                .label("Clear all")
                .tooltip("Clear filters and sort")
                .on_click(move |e, window, cx| on_clear(e, window, cx))
        });
        let last_run = self.last_run;
        let run = self.run.map(|(pending, on_run)| {
            let button = IconButton::in_bar_end(part("run"), AppIcon::Run, "Run");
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
        let controls = h_flex()
            .id(part("controls"))
            .test_support()
            .w_full()
            .h(crate::BAR_HEIGHT)
            .gap_1p5()
            .pl_2()
            .pr(rems(0.4))
            .items_center()
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1p5()
                    .items_center()
                    .overflow_hidden()
                    .when(dimmed, |row| row.opacity(0.5))
                    .children(self.views)
                    // What gives way when the width runs out.
                    .child(h_flex().flex_initial().min_w_0().gap_1p5().items_center().overflow_hidden().children(self.conditions))
                    .children(self.add.map(|add| div().flex_none().child(add)))
                    .children(limit.map(|limit| div().flex_none().child(limit)))
                    .child(div().flex_1())
                    .children(clear.map(|clear| div().flex_none().child(clear))),
            )
            .children(run);

        v_flex()
            .id(id.clone())
            .test_support()
            .flex_none()
            .w_full()
            // The one line that parts the table's query from its rows.
            .border_b_1()
            .border_color(theme.border)
            .child(query)
            .child(controls)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{TestAppContext, px};

    use super::*;
    use crate::system::harness;

    const SHORT: &str = "SELECT * FROM public.orders LIMIT 500;";
    const LONG: &str = "SELECT * FROM public.orders WHERE status = 'held' AND total > 100 AND region = 'north' AND channel = 'web' AND placed_at >= '2026-01-01' ORDER BY placed_at DESC LIMIT 500;";

    fn chips(mut bar: QueryBar, ids: [&'static str; 4]) -> QueryBar {
        for id in ids {
            bar = bar.condition(Chip::new(id, "status").detail("is").value("'held'").removable(|_, _, _| {}));
        }
        bar
    }

    /// The query is shown whole to a screen reader and to Copy; Run says "not
    /// yet run"; a click reaches Run and Clear all.
    #[gpui_kit::test]
    fn it_shows_the_query_and_acts(cx: &mut TestAppContext) {
        let (runs, clears) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        let (r, c) = (runs.clone(), clears.clone());
        let window = harness::mount_sized(cx, 800., 300., move |_, _| {
            let (r, c) = (r.clone(), c.clone());
            v_flex()
                .child(
                    QueryBar::new("set", LONG)
                        .limit(Some("500".into()), vec!["500".into(), NO_LIMIT.into()], |_, _, _| {})
                        .on_clear(move |_, _, _| c.set(c.get() + 1))
                        .run(true, move |_, _, _| r.set(r.get() + 1)),
                )
                .child(QueryBar::new("none", SHORT).limit(None, Vec::new(), |_, _, _| {}).run(false, |_, _, _| {}))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("set-sql").label(), Some(LONG));
            assert_eq!(window.find("set-run").label(), Some("Run, not yet run"));
            assert_eq!(window.find("none-run").label(), Some("Run"));
            assert_eq!(window.find("set-limit").label(), Some("Row limit: 500"));
            assert_eq!(window.find("none-limit").label(), Some("Row limit: No limit"));
            assert!(window.try_find("none-clear").is_none());
            assert!(window.try_find("set-expand").is_none(), "nothing to open it with");
            assert_eq!(window.find("set-query").bounds().size.height, window.find("none-query").bounds().size.height, "one line, however long");
        });
        harness::act(cx, window, |window, cx| {
            window.click("set-run", cx);
            window.click("set-clear", cx);
            window.click("set-copy", cx);
        });
        assert_eq!((runs.get(), clears.get()), (1, 1));
        assert_eq!(cx.read_from_clipboard().and_then(|item| item.text()), Some(LONG.to_string()), "Copy takes the whole query");
    }

    /// Opened, the query takes its lines; the button asks for the other state.
    #[gpui_kit::test]
    fn an_opened_query_takes_its_lines(cx: &mut TestAppContext) {
        let asked = Rc::new(Cell::new(false));
        let seen = asked.clone();
        let window = harness::mount_sized(cx, 400., 400., move |_, _| {
            let seen = seen.clone();
            v_flex()
                .child(QueryBar::new("shut", LONG).expand(false, move |open, _, _| seen.set(open)))
                .child(QueryBar::new("open", LONG).expand(true, |_, _, _| {}))
                .into_any_element()
        });
        // The first frame says the width; the next is drawn for it.
        for _ in 0..3 {
            harness::look(cx, window, |_, _| {});
        }
        harness::look(cx, window, |window, _| {
            assert!(window.find("open-query").bounds().size.height > window.find("shut-query").bounds().size.height);
            assert_eq!(window.find("shut-expand").expanded(), Some(false));
            assert_eq!(window.find("open-expand").expanded(), Some(true));
        });
        harness::act(cx, window, |window, cx| window.click("shut-expand", cx));
        assert!(asked.get());
    }

    /// A query that stands whole on its line has no button and is not open,
    /// whatever was asked; a cut one or one of several lines has it, and
    /// neither the query nor Copy stands elsewhere for it.
    #[gpui_kit::test]
    fn the_button_is_there_only_while_there_is_more_to_show(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 700., 400., |_, _| {
            v_flex()
                .child(QueryBar::new("fits", SHORT).expand(false, |_, _, _| {}))
                .child(QueryBar::new("fits-open", SHORT).expand(true, |_, _, _| {}))
                .child(QueryBar::new("cut", LONG).expand(false, |_, _, _| {}))
                .child(QueryBar::new("lines", "SELECT *\nFROM public.orders;").expand(false, |_, _, _| {}))
                .into_any_element()
        });
        for _ in 0..3 {
            harness::look(cx, window, |_, _| {});
        }
        harness::look(cx, window, |window, _| {
            assert!(window.try_find("fits-expand").is_none(), "nothing to open");
            assert!(window.try_find("fits-open-expand").is_none(), "nothing to close");
            let at = |bar: &str, part: &str| window.find(SharedString::from(format!("{bar}-{part}"))).bounds();
            assert_eq!(at("fits-open", "query").size.height, at("fits", "query").size.height, "it closed by itself");
            assert_eq!(at("lines", "query").size.height, at("fits", "query").size.height, "several lines, shut: one line");
            for bar in ["cut", "lines"] {
                assert_eq!(window.find(SharedString::from(format!("{bar}-expand"))).expanded(), Some(false), "{bar}");
                assert_eq!(at(bar, "sql").left(), at("fits", "sql").left(), "{bar}: the query stays");
                assert_eq!(at(bar, "copy").left(), at("fits", "copy").left(), "{bar}: Copy stays");
            }
        });
    }

    /// Narrow: the chips give way; Filter, Limit, Run and Copy stay inside.
    #[gpui_kit::test]
    fn the_chips_give_way_in_a_narrow_bar(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 380., 200., |_, _| {
            chips(QueryBar::new("narrow", LONG), ["n1", "n2", "n3", "n4"])
                .add(IconButton::labelled("narrow-add", AppIcon::Add, "Filter"))
                .limit(Some("500".into()), Vec::new(), |_, _, _| {})
                .run(false, |_, _, _| {})
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let bar = window.find("narrow").bounds();
            assert_eq!(window.find("narrow-controls").bounds().size.height, crate::BAR_HEIGHT);
            let run = window.find("narrow-run").bounds();
            for id in ["narrow-add", "narrow-limit"] {
                let it = window.find(id).bounds();
                assert!(it.size.width > px(0.) && it.right() <= run.left(), "{id} {it:?} stays before Run {run:?}");
            }
            assert!(run.right() <= bar.right());
            assert!(window.find("narrow-copy").bounds().right() <= bar.right());
        });
    }

    /// While the grid shows something else, the query line says so and offers
    /// the way back.
    #[gpui_kit::test]
    fn elsewhere_is_said_on_the_query_line(cx: &mut TestAppContext) {
        let shown = Rc::new(Cell::new(0));
        let seen = shown.clone();
        let window = harness::mount_sized(cx, 800., 300., move |_, _| {
            let seen = seen.clone();
            v_flex()
                .child(QueryBar::new("else", SHORT).elsewhere("Showing statement 2", move |_, _, _| seen.set(seen.get() + 1)))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("else-sql").label(), Some(SHORT), "the query stays the table's");
            assert!(harness::labels(window).iter().any(|l| l == "Showing statement 2"));
        });
        harness::act(cx, window, |window, cx| window.click("else-show-table", cx));
        assert_eq!(shown.get(), 1);
    }
}
