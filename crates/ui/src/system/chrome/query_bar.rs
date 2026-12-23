//! QueryBar: the bar of a table tab's query (board `table-query-bar`): the
//! Views button, the table's name or its conditions as chips, Filter, Limit,
//! Clear all, then Run with its "not yet run" dot and the Pills / SQL switch.
//! It sits above the tab's output tabs, so it says what the table's query is
//! whichever of Activity and the result is in front.
//!
//! While there are many conditions for the width, the chips give way: Filter,
//! Limit, Clear all, Run and the switch stay whole.
//!
//! Not here: what a change does (the screen runs the query), the filter
//! popover and the Views list (the screen's, given as `add` and `views`),
//! what acts on the fetched rows (find, the row count, loading more, edit
//! mode, copy and export), and the output tabs under it (`ResultStrip`).

use std::rc::Rc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, h_flex};
use gpui_kit::{
    AnyElement, App, ClipboardItem, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledText, Window, div, prelude::FluentBuilder as _, rems,
};

use crate::actions::{QUERY_CONTEXT, RunTableQuery, TABLE_CONTEXT};
use crate::system::{Chip, IconButton, OnClick, SegmentedChoice, words};
use crate::{AppIcon, Shortcut};

/// The limit's words when there is none.
const NO_LIMIT: &str = "No limit";

type OnPick = Rc<dyn Fn(usize, &mut Window, &mut App)>;
type OnSwitch = Rc<dyn Fn(bool, &mut Window, &mut App)>;

struct Limit {
    shown: Option<SharedString>,
    choices: Vec<SharedString>,
    on_pick: OnPick,
}

/// A table tab's query bar.
#[derive(IntoElement)]
pub struct QueryBar {
    id: SharedString,
    views: Option<AnyElement>,
    table: Option<SharedString>,
    conditions: Vec<Chip>,
    add: Option<AnyElement>,
    limit: Option<Limit>,
    on_clear: Option<OnClick>,
    run: Option<(bool, OnClick)>,
    on_switch: Option<OnSwitch>,
    sql: Option<SharedString>,
    elsewhere: Option<(SharedString, OnClick)>,
    joined: bool,
}

impl QueryBar {
    /// `id` is unique per bar. Its parts are named from it: `{id}-table`,
    /// `{id}-limit`, `{id}-clear`, `{id}-run`, `{id}-view` (the switch),
    /// `{id}-sql`, `{id}-copy`, `{id}-elsewhere`, `{id}-show-table`.
    pub fn new(id: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            views: None,
            table: None,
            conditions: Vec::new(),
            add: None,
            limit: None,
            on_clear: None,
            run: None,
            on_switch: None,
            sql: None,
            elsewhere: None,
            joined: false,
        }
    }

    /// The Views button at the start, with its list.
    pub fn views(mut self, views: impl IntoElement) -> Self {
        self.views = Some(views.into_any_element());
        self
    }

    /// The table's name, said while there is no condition.
    pub fn table(mut self, name: impl Into<SharedString>) -> Self {
        self.table = Some(name.into());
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

    /// Run. `pending`: what the bar says has not been run.
    pub fn run(mut self, pending: bool, on_run: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.run = Some((pending, Rc::new(on_run)));
        self
    }

    /// The Pills / SQL switch; told `true` for SQL.
    pub fn on_switch(mut self, on_switch: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_switch = Some(Rc::new(on_switch));
        self
    }

    /// The query as SQL in place of the chips, with a button that copies it.
    pub fn sql(mut self, sql: impl Into<SharedString>) -> Self {
        self.sql = Some(sql.into());
        self
    }

    /// The grid shows something else than the table's query ("Showing
    /// statement 2"): the bar says so, dims its conditions and offers the way
    /// back.
    pub fn elsewhere(mut self, said: impl Into<SharedString>, on_show_table: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.elsewhere = Some((said.into(), Rc::new(on_show_table)));
        self
    }

    /// Reads as one header with the row under it: no line between them.
    pub fn joined(mut self) -> Self {
        self.joined = true;
        self
    }
}

impl RenderOnce for QueryBar {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let id = self.id.clone();
        let part = |suffix: &str| SharedString::from(format!("{id}-{suffix}"));
        let dimmed = self.elsewhere.is_some();

        let main: AnyElement = match self.sql {
            Some(ref sql) => {
                let highlights = crate::sql_hl::highlights(sql, &theme).full_styles.clone();
                let (tip, copy) = (sql.clone(), sql.clone());
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .items_center()
                    .child(
                        div()
                            .id(part("sql"))
                            .test_support()
                            .aria_label(sql.clone())
                            .flex_1()
                            .min_w_0()
                            .pl_1()
                            .truncate()
                            .font_family(theme.mono_font_family.clone())
                            // 12.5 px, as the board's bar.
                            .text_size(rems(0.8333))
                            .text_color(theme.foreground)
                            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                            .child(StyledText::new(sql.clone()).with_highlights(highlights)),
                    )
                    .child(
                        IconButton::in_bar(part("copy"), AppIcon::Copy, "Copy query")
                            .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy.to_string()))),
                    )
                    .into_any_element()
            }
            None => {
                let said = self.table.filter(|_| self.conditions.is_empty()).map(|name| {
                    words(name).id(part("table")).px_1().font_family(theme.mono_font_family.clone()).text_xs().text_color(theme.muted_foreground)
                });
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
                        .dropdown_menu(move |mut menu: PopupMenu, _, _| {
                            for (ix, choice) in choices.iter().enumerate() {
                                let on_pick = on_pick.clone();
                                menu = menu.item(
                                    PopupMenuItem::new(choice.clone())
                                        .checked(*choice == current)
                                        .on_click(move |_, window, cx| on_pick(ix, window, cx)),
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
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1p5()
                    .items_center()
                    .overflow_hidden()
                    .children(self.views)
                    // What gives way when the width runs out.
                    .child(h_flex().flex_initial().min_w_0().gap_1p5().items_center().overflow_hidden().children(said).children(self.conditions))
                    .children(self.add.map(|add| div().flex_none().child(add)))
                    .children(limit.map(|limit| div().flex_none().child(limit)))
                    .child(div().flex_1())
                    .children(clear.map(|clear| div().flex_none().child(clear)))
                    .into_any_element()
            }
        };

        let elsewhere = self.elsewhere.map(|(said, on_show)| {
            h_flex()
                .flex_none()
                .gap_1p5()
                .pr_1p5()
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

        let sql_mode = self.sql.is_some();
        let run = self.run.map(|(pending, on_run)| {
            IconButton::in_bar(part("run"), AppIcon::Run, "Run")
                .primary()
                .dot(pending)
                .tooltip(if pending { "Run, not yet run" } else { "Run" })
                .shortcut(Box::new(RunTableQuery), Some(TABLE_CONTEXT))
                .on_click(move |e, window, cx| on_run(e, window, cx))
        });
        let switch = self.on_switch.map(|on_switch| {
            SegmentedChoice::new(part("view"), usize::from(sql_mode), move |ix, window, cx| on_switch(ix == 1, window, cx))
                .icon_option("Pills", gpui_kit::assets::IconName::Pill)
                .icon_option("SQL", gpui_kit::assets::IconName::Code)
        });

        h_flex()
            .id(id.clone())
            .test_support()
            .flex_none()
            .w_full()
            .h(crate::BAR_HEIGHT)
            .gap_1p5()
            .pl_2()
            .pr(rems(0.4))
            .items_center()
            .when(!self.joined, |bar| bar.border_b_1().border_color(theme.border))
            .children(elsewhere)
            .child(h_flex().flex_1().min_w_0().gap_1p5().items_center().when(dimmed, |row| row.opacity(0.5)).child(main))
            .child(h_flex().flex_none().gap_1().items_center().children(run).children(switch))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use gpui_kit::component::v_flex;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{TestAppContext, px};

    use super::*;
    use crate::system::harness;

    fn chips(mut bar: QueryBar, ids: [&'static str; 4]) -> QueryBar {
        for id in ids {
            bar = bar.condition(Chip::new(id, "status").detail("is").value("'held'").removable(|_, _, _| {}));
        }
        bar
    }

    /// The name is said only without conditions; Run says "not yet run"; a
    /// click reaches Run, Clear all and the switch.
    #[gpui_kit::test]
    fn it_says_the_query_and_acts(cx: &mut TestAppContext) {
        let (runs, clears, sql) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)), Rc::new(Cell::new(false)));
        let (r, c, s) = (runs.clone(), clears.clone(), sql.clone());
        let window = harness::mount_sized(cx, 800., 200., move |_, _| {
            let (r, c, s) = (r.clone(), c.clone(), s.clone());
            v_flex()
                .child(
                    QueryBar::new("set")
                        .table("public.orders")
                        .condition(Chip::new("set-chip", "status").detail("is").value("'held'"))
                        .limit(Some("500".into()), vec!["500".into(), NO_LIMIT.into()], |_, _, _| {})
                        .on_clear(move |_, _, _| c.set(c.get() + 1))
                        .run(true, move |_, _, _| r.set(r.get() + 1))
                        .on_switch(move |on, _, _| s.set(on)),
                )
                .child(QueryBar::new("none").table("public.orders").limit(None, Vec::new(), |_, _, _| {}).run(false, |_, _, _| {}))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert!(window.try_find("set-table").is_none(), "a condition takes the name's place");
            assert!(window.try_find("none-table").is_some());
            assert_eq!(window.find("set-run").label(), Some("Run, not yet run"));
            assert_eq!(window.find("none-run").label(), Some("Run"));
            assert_eq!(window.find("set-limit").label(), Some("Row limit: 500"));
            assert_eq!(window.find("none-limit").label(), Some("Row limit: No limit"));
            assert!(window.try_find("none-clear").is_none());
        });
        harness::act(cx, window, |window, cx| {
            window.click("set-run", cx);
            window.click("set-clear", cx);
        });
        harness::act(cx, window, |window, cx| {
            window.render_frame(cx);
            window.within("set-view").click(1usize, cx);
        });
        assert_eq!((runs.get(), clears.get(), sql.get()), (1, 1, true));
    }

    /// Narrow: the chips give way, Filter, Limit and Run stay inside the bar.
    #[gpui_kit::test]
    fn the_chips_give_way_in_a_narrow_bar(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 440., 100., |_, _| {
            chips(QueryBar::new("narrow"), ["n1", "n2", "n3", "n4"])
                .add(IconButton::labelled("narrow-add", AppIcon::Add, "Filter"))
                .limit(Some("500".into()), Vec::new(), |_, _, _| {})
                .run(false, |_, _, _| {})
                .on_switch(|_, _, _| {})
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let bar = window.find("narrow").bounds();
            assert_eq!(bar.size.height, crate::BAR_HEIGHT);
            let run = window.find("narrow-run").bounds();
            for id in ["narrow-add", "narrow-limit"] {
                let it = window.find(id).bounds();
                assert!(it.size.width > px(0.) && it.right() <= run.left(), "{id} {it:?} stays before Run {run:?}");
            }
            assert!(run.right() <= bar.right());
        });
    }

    /// As SQL, and while the grid shows something else.
    #[gpui_kit::test]
    fn it_shows_sql_and_says_when_the_grid_shows_something_else(cx: &mut TestAppContext) {
        let shown = Rc::new(Cell::new(0));
        let seen = shown.clone();
        let window = harness::mount_sized(cx, 800., 200., move |_, _| {
            let seen = seen.clone();
            v_flex()
                .child(QueryBar::new("sql").sql("SELECT * FROM public.orders LIMIT 500").on_switch(|_, _, _| {}))
                .child(QueryBar::new("else").table("public.orders").elsewhere("Showing statement 2", move |_, _, _| seen.set(seen.get() + 1)))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("sql").bounds().size.height, crate::BAR_HEIGHT);
            assert_eq!(window.find("sql-sql").label(), Some("SELECT * FROM public.orders LIMIT 500"));
            assert_eq!(window.find("sql-view-value").label(), Some("SQL selected, of Pills, SQL"));
            assert!(harness::labels(window).iter().any(|l| l == "Showing statement 2"));
        });
        harness::act(cx, window, |window, cx| window.click("else-show-table", cx));
        assert_eq!(shown.get(), 1);
    }
}
