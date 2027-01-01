//! Board `panel-places`: the tabs inside a panel, Table details' Columns, Keys
//! & indexes and DDL, in the look and on the height of the results' tabs (the
//! user: "It looks shorter than the rest", "This looks like new one. That
//! should not be the case").
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new; the results' segment, raised on its track.
//! - Type: none new.
//! - Layout: 32 px like every bar, its line level with the query's line beside
//!   it.
//! - One idea: two looks of tabs in the whole app. The window's are opened,
//!   moved and closed; everywhere else tabs are fixed places, and are segments.
//!
//! Reviewed against the defaults it could fall into: the kit's own tab bar is
//! the third look this removes; the window tabs' look says "can be closed"; a
//! menu of places would hide two of three.
//!
//! Not here: the tabs (`jnana_ui::system::SheetTabs`), the panel (`pane`).

use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window, div, px, rems};
use jnana_ui::system::{IconButton, QueryBar, ResultItem, ResultStrip, SectionHeader, SheetTab, SheetTabs};
use jnana_ui::{Accent, AppIcon};

use super::pane::{Front, Pane, Place, Start};
use super::{LEAST, USUAL};
use crate::table_query_bar::filter_button;
use crate::{Board, EntryPoint};

pub const PANEL_PLACES: Board = Board {
    id: "panel-places",
    phase: "42",
    title: "The tabs inside a panel: the results' look, every bar's height",
    note: "The lines of both sides are level. A narrow panel says Keys for Keys & indexes before anything is cut. The place chosen stays when the table changes. Edit schema's sheets are the same component.",
    entry_points: &[
        EntryPoint { place: "a tab in Table details", opens: "that place; with another table shown it stays (today: back to Columns). A view has no keys: Columns", new: true },
        EntryPoint { place: "←, →, Home and End on a tab, then ↵ or Space", opens: "move along the tabs, and choose: the kit's keys, as on the results' tabs", new: false },
        EntryPoint { place: "the Filter button at the tabs' end (Columns only)", opens: "the field in the tabs' place, with the keyboard; again, Esc or ✕ closes it", new: true },
        EntryPoint { place: "⌘F with the keyboard in the panel", opens: "the same field, as in the other panels", new: true },
        EntryPoint { place: "the Copy button beside Refresh", opens: "every column name, copied (moved from the removed filter line)", new: true },
        EntryPoint { place: "⌘I; ⌘⇧I; \"Table details\" in a table's menu", opens: "the panel, unchanged", new: false },
        EntryPoint { place: "a tab over the sheets in Edit schema, and its New button", opens: "unchanged", new: false },
    ],
    size: (1380., 1580.),
    root: "panel-places",
    render,
};

const SQL: &str = "SELECT * FROM public.orders LIMIT 1000;";
/// Beside the panel: the front tab's own bars.
const BESIDE: f32 = 270.;

fn key(id: &str, what: &str) -> SharedString {
    format!("{id}-{what}").into()
}

fn path(id: &'static str, words: String, cx: &App) -> AnyElement {
    let theme = cx.theme();
    h_flex()
        .flex_none()
        .w_full()
        .h(jnana_ui::BAR_HEIGHT)
        .px_3()
        .items_center()
        .border_b_1()
        .border_color(theme.border)
        .child(Label::new(words).id(key(id, "path")).truncate().text_xs().text_color(theme.muted_foreground))
        .into_any_element()
}

/// The front tab's bars at the panel's left.
fn beside(id: &'static str, front: Front, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let bars: Vec<AnyElement> = match front {
        Front::Table(_) => vec![
            path(id, format!("shop / public / {}", front.table()), cx),
            QueryBar::new(key(id, "bar"), format!("SELECT * FROM public.{} LIMIT 1000;", front.table()))
                .views(IconButton::in_bar(key(id, "views"), AppIcon::History, "Views"))
                .filter(filter_button(id, 0, ""))
                .limit(Some("1,000".into()), Vec::new(), |_, _, _| {})
                .run(false, |_, _, _| {})
                .into_any_element(),
            ResultStrip::named(key(id, "strip"), 1, |_, _, _| {}).item(ResultItem::new(1, "Rows").rows(500)).into_any_element(),
        ],
        Front::Query(_) => vec![
            path(id, "shop / public / All orders".into(), cx),
            div().flex_none().w_full().h(rems(5.)).p_2().font_family(theme.mono_font_family.clone()).text_xs().child(Label::new(SQL).id(key(id, "sql")).truncate()).into_any_element(),
            div().w_full().border_t_1().border_color(theme.border).into_any_element(),
            ResultStrip::named(key(id, "strip"), 0, |_, _, _| {}).into_any_element(),
        ],
    };
    v_flex().flex_none().w(px(BESIDE)).h_full().overflow_hidden().border_r_1().border_color(theme.border).children(bars).into_any_element()
}

/// The panel `width` px wide beside the front tab.
fn state(id: &'static str, title: &'static str, width: f32, start: Start, window: &mut Window, cx: &mut App) -> AnyElement {
    let pane = window.use_keyed_state(SharedString::from(id), cx, |window, cx| Pane::new(id, start, window, cx));
    let left = beside(id, start.front, cx);
    v_flex()
        .flex_none()
        .w(px(BESIDE + width + 2.))
        .child(SectionHeader::new(key(id, "title"), title))
        .child(
            h_flex()
                .w_full()
                .h(rems(17.))
                .items_start()
                .overflow_hidden()
                .border_1()
                .border_color(cx.theme().border)
                .child(left)
                .child(div().flex_none().w(px(width)).h_full().child(pane)),
        )
        .into_any_element()
}

/// Edit schema's sheets, `width` rem wide.
fn sheets(id: &'static str, title: &'static str, width: f32) -> AnyElement {
    let tabs = SheetTabs::new(key(id, "kinds"), 0, |_, _, _| {})
        .tab(SheetTab::new(AppIcon::ForeignKey, "Foreign keys", 2).hue(Accent::ForeignKey))
        .tab(SheetTab::new(AppIcon::Index, "Indexes", 3).changed(true))
        .tab(SheetTab::new(AppIcon::Unique, "Unique", 1))
        .tab(SheetTab::new(AppIcon::Checks, "Checks", 1).refused(true))
        .add("New foreign key", |_, _, _| {});
    v_flex().flex_none().w(rems(width)).child(SectionHeader::new(key(id, "title"), title)).child(tabs).into_any_element()
}

fn render(window: &mut Window, cx: &mut App) -> AnyElement {
    let orders = Start::new("orders", Front::Table("orders"));
    let beside_query = Start::new("orders", Front::Query("orders"));
    let line = |states: Vec<AnyElement>| h_flex().w_full().px_3().gap_4().items_start().children(states);
    let usual = vec![
        state("pp-table", "Beside a table tab", USUAL, orders, window, cx),
        state("pp-query", "Beside a query tab", USUAL, Start { place: Place::Keys, ..beside_query }, window, cx),
    ];
    let narrow = vec![
        state("pp-least", "Narrowest", LEAST, Start { place: Place::Keys, ..orders }, window, cx),
        state("pp-view", "A view: two places", LEAST, Start::new("order_totals", Front::Table("order_totals")), window, cx),
    ];
    // The Filter button at the tabs' end: the field stands in their place.
    let shipments = Start::new("shipments", Front::Table("shipments"));
    let filtered = vec![
        state("pp-shipments", "The Filter button at the end", USUAL, shipments, window, cx),
        state("pp-filter", "Filtering the columns", USUAL, Start { find: "cost", ..shipments }, window, cx),
    ];
    v_flex()
        .id(PANEL_PLACES.root)
        .w_full()
        .gap(rems(0.8))
        .pb(rems(1.))
        .bg(cx.theme().background)
        .child(line(usual))
        .child(line(narrow))
        .child(line(filtered))
        .child(line(vec![sheets("pp-sheets", "Edit schema’s sheets", 48.), sheets("pp-sheets-least", "Narrow", 26.)]))
        .test_support()
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use gpui_kit::{AppContext as _, TestAppContext};
    use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};

    use super::*;

    /// Beside a table tab the panel's tabs and the query's line end level.
    #[gpui_kit::test]
    fn the_places_stand_level_with_the_query(cx: &mut TestAppContext) {
        crate::tests::setup(cx);
        let window = crate::tests::open(&PANEL_PLACES, cx);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            for id in ["pp-table", "pp-least", "pp-view"] {
                let (places, query) = (window.find(key(id, "tabs")).bounds(), window.find(key(id, "bar")).bounds());
                assert_eq!(places.size.height, jnana_ui::BAR_HEIGHT, "{id}");
                assert!((places.bottom() - query.bottom()).abs() <= px(0.5), "{id}: {places:?} beside {query:?}");
            }
            assert!(window.try_find(key("pp-shipments", "tabs-field")).is_none(), "no field until asked for");
            assert!(window.try_find(key("pp-filter", "tabs-field")).is_some(), "the field stands in the tabs' row");
        })
        .expect("the window is open");
    }
}
