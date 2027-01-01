//! Board `tabs-from-panel`: the window's top with the tabs starting on the
//! left panel's border line (the user: "I want the tabs on the tab bar to
//! start from the rightmost line of the left panel when the left panel is
//! open"). Today they follow Back and Forward, so they start over the middle
//! of the panel, above something they have nothing to do with.
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. Bar and panel already have one ground, so only the
//!   border line is carried up between them.
//! - Type: none new.
//! - Layout: one vertical line from the window's top edge to its foot. Left
//!   of it is what belongs to the window and the panel, right of it what
//!   belongs to the documents. The sidebar toggle, Back and Forward stay
//!   where they are; the room after them is empty bar, to drag the window by.
//! - One idea: that line. Nothing is put in the room it opens.
//!
//! Reviewed against the defaults it could fall into: Back and Forward set
//! against the line would move under the pointer whenever the panel does; a
//! connection name there would say twice what the panel's header says right
//! under it. What it costs: the tabs lose the room over the panel (about one
//! tab at the default width) until the panel is closed.
//!
//! Not here: the piece before the tabs (`jnana_ui::system::BarStart`), the
//! tabs' widths (`tab_widths`; these are the `tabs-overflow` board's
//! stand-ins) and the strip's count chips (board `tabs-overflow`).

use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window, div, prelude::FluentBuilder as _, px, rems,
};
use jnana_db::{EngineMark, ObjectKind};
use jnana_ui::system::{BarStart, EmptyState, HiddenTabsChip, IconButton, ListRow, MarkColumn, ObjectMark, StatusDot, StripSide, Tone};
use jnana_ui::{AppIcon, TAB_HEIGHT, TITLE_BAR_HEIGHT, bar_chevron_button, engine_icon};

use crate::connection_form::part;
use crate::tabs_overflow::{TAB_REMS, tab};
use crate::{Board, EntryPoint};

pub const TABS_FROM_PANEL: Board = Board {
    id: "tabs-from-panel",
    phase: "41",
    title: "The tabs start at the left panel's line",
    note: "The panel's border line runs up through the bar, and the tabs start there at any width of the panel. The window's controls keep their place. With the panel closed the tabs follow them, as today.",
    entry_points: &[
        EntryPoint { place: "⌘B and the sidebar button in the bar", opens: "shows or hides the panel; the tabs start at its line, or after Forward (the keys are unchanged)", new: false },
        EntryPoint { place: "the rail's icons", opens: "the panel on that view, or hides it", new: false },
        EntryPoint { place: "dragging the panel's border line", opens: "a wider or narrower panel; the tabs' start goes with the line", new: false },
        EntryPoint { place: "⌘T, the +, \"New query tab\" where no tab is open", opens: "a query tab", new: false },
        EntryPoint { place: "⌃`, the + menu, \"New terminal\" where no tab is open", opens: "a terminal", new: false },
    ],
    size: (1280., 2120.),
    root: "tabs-from-panel",
    render,
};

/// The panel's widths, in rem: as it comes, and the two ends of its drag.
const DEFAULT: f32 = 16.5;
const NARROW: f32 = 12.5;
const WIDE: f32 = 26.25;

const FEW: [&str; 3] = ["orders", "customers", "payments"];
const MANY: [&str; 9] = ["customers", "orders", "order_items", "products", "shipments", "invoices", "payments", "refunds", "audit_log"];
/// With many tabs: how many tabs' width is in view, and how many the strip is
/// scrolled by.
const IN_VIEW: f32 = 5.1;
const SCROLLED: f32 = 1.5;

/// The tabs of a state.
#[derive(Clone, Copy, PartialEq)]
enum Tabs {
    Few,
    Many,
    None,
}

/// One state of the window's top.
#[derive(Clone, Copy)]
struct Top {
    id: &'static str,
    heading: &'static str,
    title: &'static str,
    /// The left panel's width in rem; `None`: closed.
    panel: Option<f32>,
    tabs: Tabs,
    full_screen: bool,
}

const STATES: [Top; 8] = [
    Top { id: "tp-open", heading: "tp-h-open", title: "The panel open, at its default width", panel: Some(DEFAULT), tabs: Tabs::Few, full_screen: false },
    Top { id: "tp-wide", heading: "tp-h-wide", title: "Dragged to its widest", panel: Some(WIDE), tabs: Tabs::Few, full_screen: false },
    Top { id: "tp-narrow", heading: "tp-h-narrow", title: "Dragged to its narrowest", panel: Some(NARROW), tabs: Tabs::Few, full_screen: false },
    Top { id: "tp-closed", heading: "tp-h-closed", title: "The panel closed", panel: None, tabs: Tabs::Few, full_screen: false },
    Top { id: "tp-many", heading: "tp-h-many", title: "More tabs than fit, scrolled", panel: Some(DEFAULT), tabs: Tabs::Many, full_screen: false },
    Top { id: "tp-none", heading: "tp-h-none", title: "Connected, no tab open", panel: Some(DEFAULT), tabs: Tabs::None, full_screen: false },
    Top { id: "tp-full", heading: "tp-h-full", title: "Full screen", panel: Some(DEFAULT), tabs: Tabs::Few, full_screen: true },
    Top { id: "tp-full-closed", heading: "tp-h-full-closed", title: "Full screen, the panel closed", panel: None, tabs: Tabs::Few, full_screen: true },
];

fn key(id: &str, what: &str) -> SharedString {
    format!("{id}-{what}").into()
}

/// macOS's own three buttons, which the window draws over the bar.
fn window_buttons(id: &str, cx: &App) -> AnyElement {
    let ink = cx.theme().muted_foreground.opacity(0.35);
    h_flex()
        .id(key(id, "window-buttons"))
        .test_support()
        .role(Role::Image)
        .aria_label("The window's own buttons")
        .absolute()
        .top_0()
        .bottom_0()
        .left(rems(0.85))
        .gap(rems(0.53))
        .items_center()
        .children((0..3).map(|_| div().size(rems(0.8)).rounded_full().bg(ink)))
        .into_any_element()
}

/// The tabs and, right after them, the + and its menu.
fn strip(id: &str, tabs: Tabs, cx: &App) -> AnyElement {
    let drawn = |titles: &[&'static str], front: usize| -> Vec<AnyElement> { titles.iter().enumerate().map(|(n, t)| tab(&key(id, &format!("tab-{n}")), t, n == front, cx)).collect() };
    let edge = || div().absolute().top_0().bottom_0().flex().items_center();
    let row = match tabs {
        Tabs::Few => h_flex().flex_none().children(drawn(&FEW, 0)).into_any_element(),
        Tabs::Many => {
            // A tab cut by an edge counts as hidden, as in the strip.
            let left = SCROLLED.ceil() as usize;
            let right = MANY.len() - (SCROLLED + IN_VIEW).floor() as usize;
            div()
                .relative()
                .flex_none()
                .w(rems(IN_VIEW * TAB_REMS))
                .h(TAB_HEIGHT)
                .overflow_hidden()
                .child(h_flex().absolute().top_0().bottom_0().left(rems(-SCROLLED * TAB_REMS)).children(drawn(&MANY, 3)))
                .child(edge().left(px(0.)).child(HiddenTabsChip::new(key(id, "hidden-left"), StripSide::Left, left).over_tabs()))
                .child(edge().right(px(0.)).child(HiddenTabsChip::new(key(id, "hidden-right"), StripSide::Right, right).over_tabs()))
                .into_any_element()
        }
        Tabs::None => div().flex_none().w_1().into_any_element(),
    };
    h_flex()
        .id(key(id, "tabs"))
        .test_support()
        .flex_none()
        .h(TAB_HEIGHT)
        .items_center()
        .child(row)
        .child(IconButton::in_title_bar(key(id, "new"), AppIcon::Add, "New query tab"))
        .child(div().flex_none().ml(rems(-4. / 15.)).child(bar_chevron_button(key(id, "new-menu"), IconName::ChevronDown).accessibility_label("New tab menu")))
        .into_any_element()
}

/// The bar's right end, which doesn't change.
fn bar_end(id: &str, count: usize, cx: &App) -> AnyElement {
    let theme = cx.theme();
    h_flex()
        .flex_none()
        .items_center()
        .gap_0p5()
        .pr_2()
        .child(Label::new(count.to_string()).id(key(id, "count")).text_xs().font_weight(FontWeight::MEDIUM).text_color(theme.muted_foreground))
        .child(IconButton::in_title_bar(key(id, "list"), AppIcon::TabList, "Tab list"))
        .child(IconButton::in_title_bar(key(id, "more"), AppIcon::More, "More"))
        .child(div().mx_1().w(px(1.)).h(rems(1.125)).bg(theme.border))
        .child(IconButton::in_title_bar(key(id, "details"), AppIcon::Inspector, "Table details"))
        .child(IconButton::in_title_bar(key(id, "preferences"), AppIcon::Preferences, "Preferences"))
        .into_any_element()
}

fn title_bar(top: &Top, window: &Window, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let id = top.id;
    let open = top.panel.is_some();
    let line = top.panel.map(|width| jnana_ui::RAIL_WIDTH + rems(width).to_pixels(window.rem_size()));
    let count = match top.tabs {
        Tabs::Few => FEW.len(),
        Tabs::Many => MANY.len(),
        Tabs::None => 0,
    };
    let start = BarStart::new(key(id, "start"))
        .window_buttons(!top.full_screen)
        .panel_line(line)
        .control(IconButton::in_title_bar(key(id, "toggle"), AppIcon::Sidebar, if open { "Hide sidebar" } else { "Show sidebar" }).pressed(open))
        .control(IconButton::in_title_bar(key(id, "back"), AppIcon::Back, "Back"))
        .control(IconButton::in_title_bar(key(id, "forward"), AppIcon::Forward, "Forward").disabled_because("nothing to go forward to"));
    h_flex()
        .relative()
        .flex_none()
        .w_full()
        .h(TITLE_BAR_HEIGHT)
        .bg(theme.title_bar)
        .border_b_1()
        .border_color(theme.title_bar_border)
        .child(start)
        // On the bar's hairline row, as the app stands its tabs.
        .child(div().relative().top(px(1.)).h_full().flex().flex_none().items_end().child(strip(id, top.tabs, cx)))
        .child(div().flex_1())
        .child(bar_end(id, count, cx))
        .when(!top.full_screen, |bar| bar.child(window_buttons(id, cx)))
        .into_any_element()
}

fn rail(id: &str, open: bool, cx: &App) -> AnyElement {
    let theme = cx.theme();
    // With the panel closed the connection's mark stands here.
    let connection = (!open).then(|| {
        let dot = div().absolute().right(rems(-0.25)).bottom(rems(-0.25)).child(StatusDot::new(Tone::Success).label("Connected").id(key(id, "rail-dot")));
        h_flex()
            .flex_none()
            .size(jnana_ui::RAIL_BUTTON)
            .justify_center()
            .child(div().relative().child(engine_icon(EngineMark::Postgres, cx).size(jnana_ui::RAIL_ICON)).child(dot))
    });
    v_flex()
        .flex_none()
        .w(jnana_ui::RAIL_WIDTH)
        .h_full()
        .overflow_hidden()
        .items_center()
        .gap_1()
        .py(rems(0.375))
        .bg(theme.sidebar)
        .border_r_1()
        .border_color(theme.border)
        .children(connection)
        .child(IconButton::in_rail(key(id, "rail-connections"), AppIcon::Connections, "Connections"))
        .child(IconButton::in_rail(key(id, "rail-database"), AppIcon::Database, "Database").pressed(open))
        .child(IconButton::in_rail(key(id, "rail-scripts"), AppIcon::Scripts, "Scripts"))
        .into_any_element()
}

/// The top of the Database panel, under the connection's header.
fn panel(id: &str, width: f32, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let name = ListRow::new(key(id, "connection"), "Shop")
        .summary(Tone::Muted, "localhost:5432/shop")
        .trailing(MarkColumn::new(Icon::new(AppIcon::Expanded).xsmall().text_color(theme.muted_foreground)));
    let header = h_flex()
        .flex_none()
        .w_full()
        .items_center()
        .p(rems(0.5))
        .border_b_1()
        .border_color(theme.border)
        .child(div().flex_none().pl(rems(0.5)).child(engine_icon(EngineMark::Postgres, cx).size(jnana_ui::TWO_LINE_MARK)))
        .child(div().flex_1().min_w_0().child(name));
    let bar = h_flex()
        .flex_none()
        .w_full()
        .h(jnana_ui::BAR_HEIGHT)
        .items_center()
        .gap(rems(0.25))
        .pl(rems(1.))
        .pr(rems(0.7))
        .border_b_1()
        .border_color(theme.border)
        .child(div().flex_1().min_w_0().child(Label::new("Database").id(key(id, "panel-name")).truncate().text_size(rems(14. / 15.)).font_weight(FontWeight::SEMIBOLD)))
        .child(IconButton::in_bar(key(id, "panel-filter"), AppIcon::Filter, "Filter"))
        .child(IconButton::in_bar(key(id, "panel-refresh"), AppIcon::Refresh, "Refresh"));
    let rows = FEW.iter().map(|name| ListRow::new(key(id, &format!("row-{name}")), *name).leading(ObjectMark::table(ObjectKind::Table)));
    v_flex()
        .flex_none()
        .w(rems(width))
        .h_full()
        .overflow_hidden()
        .bg(theme.sidebar)
        .child(header)
        .child(bar)
        .child(v_flex().w_full().px(rems(0.5)).py(rems(0.25)).children(rows))
        .into_any_element()
}

/// The documents' part: the front tab's first lines, or what stands there
/// with no tab.
fn documents(id: &str, tabs: Tabs, cx: &App) -> AnyElement {
    let theme = cx.theme();
    if tabs == Tabs::None {
        return v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .justify_center()
            .child(
                EmptyState::new(key(id, "empty"), AppIcon::Query, "No tabs open")
                    .description("A table in the panel opens in a tab too.")
                    .action(key(id, "empty-query"), "New query tab", |_, _, _| {})
                    .other_action(key(id, "empty-terminal"), "New terminal", |_, _, _| {}),
            )
            .into_any_element();
    }
    let table = if tabs == Tabs::Many { "products" } else { "orders" };
    let path = h_flex()
        .flex_none()
        .w_full()
        .h(jnana_ui::BAR_HEIGHT)
        .items_center()
        .px(rems(1.))
        .border_b_1()
        .border_color(theme.border)
        .child(Label::new(format!("Shop / public / {table}")).id(key(id, "path")).text_xs().text_color(theme.muted_foreground));
    v_flex().flex_1().min_w_0().h_full().child(path).into_any_element()
}

/// The window's top in one state, cut a little under the bar.
fn window_top(top: &Top, window: &Window, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let height = if top.tabs == Tabs::None { 15. } else { 10. };
    let body = h_flex()
        .w_full()
        .h(rems(height))
        .overflow_hidden()
        .items_start()
        .child(rail(top.id, top.panel.is_some(), cx))
        .children(top.panel.map(|width| panel(top.id, width, cx)))
        // The panel's border line, as its resize handle draws it.
        .when(top.panel.is_some(), |body| body.child(div().id(key(top.id, "line")).test_support().flex_none().w(px(1.)).h_full().bg(theme.border)))
        .child(documents(top.id, top.tabs, cx));
    v_flex()
        .w(rems(83.))
        .flex_none()
        .overflow_hidden()
        .bg(theme.background)
        .border_1()
        .border_color(theme.border)
        .child(title_bar(top, window, cx))
        .child(body)
        .into_any_element()
}

fn render(window: &mut Window, cx: &mut App) -> AnyElement {
    let (window, cx): (&Window, &App) = (window, cx);
    v_flex()
        .id(TABS_FROM_PANEL.root)
        .w_full()
        .items_start()
        .bg(cx.theme().background)
        .px(rems(1.))
        .py(rems(0.8))
        .gap(rems(1.2))
        .children(STATES.iter().map(|top| part(top.heading, top.title, window_top(top, window, cx))))
        .test_support()
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AppContext as _, TestAppContext};

    use super::*;

    /// In every state with the panel open, the tabs start where its line
    /// ends, and the bar's line stands right over it.
    #[gpui_kit::test]
    fn the_tabs_start_at_the_panels_line(cx: &mut TestAppContext) {
        crate::tests::setup(cx);
        let window = crate::tests::open(&TABS_FROM_PANEL, cx);
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            for top in STATES.iter().filter(|top| top.panel.is_some()) {
                let at = |what: &str| window.find(key(top.id, what)).bounds();
                let (line, start, tabs) = (at("line"), at("start"), at("tabs"));
                assert!((start.right() - line.right()).abs() <= px(0.5), "{}: the bar's line {start:?} over the panel's {line:?}", top.id);
                assert!((tabs.left() - line.right()).abs() <= px(0.5), "{}: the tabs {tabs:?} from the line {line:?}", top.id);
            }
        })
        .expect("the window is open");
    }
}
