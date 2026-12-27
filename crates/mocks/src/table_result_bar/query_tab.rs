//! A query tab's result panel on the board `table-result-bar`: the result's
//! commands on its tab bar, before the panel's own buttons.
//!
//! From the left: Activity, the results, room, the commands of the result in
//! front, a hairline, the panel's buttons. The panel's are last and always
//! there, so they never move; the hairline comes and goes with the commands.
//! Where it gets narrow the tabs scroll first, then Raw and Export go into ⋯,
//! then Edit and Copy after them: nothing is ever out of reach.
//!
//! Not here: the commands themselves and the table tab's states (the parent),
//! the editor over the panel (drawn here only beside a panel docked at the
//! right, as words).

use gpui_kit::px;
use jnana_ui::actions::{DockOutput, MaximizeOutput, ToggleOutput};

use super::*;

const REFUNDS: &str = "SELECT id, customer, status, total FROM refunds WHERE status = 'open';";
const TOTALS: &str = "SELECT status, count(*) FROM refunds GROUP BY status;";
const CLOSE: &str = "UPDATE refunds SET status = 'closed' WHERE amount < 20;";

/// The panel's width when it docks at the right (rem), the app's default.
const DOCKED: f32 = 32.5;
/// Under 30 rem, and under 20 rem: the narrowest the panel gets is 16.
const TIGHT: f32 = 25.;
const NARROWEST: f32 = 16.;

/// Which of the commands stand on the bar; the rest are in ⋯.
#[derive(Clone, Copy, PartialEq)]
enum Shown {
    All,
    EditAndCopy,
    /// All of them in ⋯.
    InMenu,
    /// There is no result to act on.
    Nothing,
}

/// The end of the bar: the result's commands, a hairline, the panel's buttons.
fn end(id: &'static str, shown: Shown, edit: Edit, folded: bool, cx: &App) -> AnyElement {
    let commands = match shown {
        Shown::All => Some(command_row(id, edit, None, true)),
        Shown::EditAndCopy => Some(command_row(id, edit, None, false)),
        Shown::InMenu | Shown::Nothing => None,
    };
    let more = IconButton::in_bar_end(part(id, "options"), AppIcon::More, "Panel options").dropdown_menu(move |menu, _, _| {
        let menu = if shown == Shown::InMenu { menu.item(PopupMenuItem::new("Edit rows")).item(PopupMenuItem::new("Copy")) } else { menu };
        let menu = match shown {
            Shown::EditAndCopy | Shown::InMenu => menu.item(PopupMenuItem::new("Show raw results")).item(PopupMenuItem::new("Export…")).separator(),
            _ => menu,
        };
        menu.label("Dock panel")
            .item(PopupMenuItem::new("Bottom").checked(true))
            .item(PopupMenuItem::new("Right").action(Box::new(DockOutput)))
            .item(PopupMenuItem::new("Fill (maximize)").action(Box::new(MaximizeOutput)))
    });
    let (icon, label) = if folded { (AppIcon::Up, "Show panel") } else { (AppIcon::Expanded, "Hide panel") };
    // 1 px: the hairline between the result's commands and the panel's.
    let hairline = commands.is_some().then(|| div().flex_none().w(px(1.)).h(rems(1.)).mx_1().bg(cx.theme().border));
    h_flex()
        .gap_1()
        .items_center()
        .children(commands)
        .children(hairline)
        .child(more)
        .child(IconButton::in_bar_end(part(id, "size"), AppIcon::Maximize, "Maximize panel").shortcut(Box::new(MaximizeOutput), None).on_click(|_, _, _| {}))
        .child(IconButton::in_bar_end(part(id, "fold"), icon, label).shortcut(Box::new(ToggleOutput), None).on_click(|_, _, _| {}))
        .into_any_element()
}

fn refunds() -> ResultItem {
    ResultItem::new(1, "Open refunds").rows(4)
}

/// The line under a result of the last run.
fn took() -> BottomLine {
    BottomLine::new().count(Some("4 rows".into())).hint(Some("8 ms".into()))
}

/// The panel: its bar and what is in front.
fn panel(id: &'static str, strip: ResultStrip, body: AnyElement, cx: &App) -> AnyElement {
    v_flex()
        .id(part(id, "panel"))
        .w_full()
        .border_1()
        .border_color(cx.theme().border)
        .child(strip)
        .child(div().w_full().h(rems(BODY)).overflow_hidden().child(body))
        .into_any_element()
}

fn several(window: &mut Window, cx: &mut App) -> AnyElement {
    let id = "tr-q-several";
    let body = result("tr-q-several-grid", HELD_ROWS, took(), window, cx);
    let strip = tabs(id, 1, 9)
        .item(refunds())
        .item(ResultItem::new(2, "Refund totals").rows(2))
        .item(ResultItem::new(4, "All orders").rows(500).more())
        .trailing(end(id, Shown::All, Edit::Off, false, cx));
    panel(id, strip, body, cx)
}

/// Rows opened from Activity: their own Raw, Copy and Export, no Edit; Run
/// again stays under them.
fn opened(window: &mut Window, cx: &mut App) -> AnyElement {
    let id = "tr-q-opened";
    let again = IconButton::labelled(part(id, "again"), AppIcon::Run, "Run again").on_click(|_, _, _| {}).into_any_element();
    let line = BottomLine::new().count(Some("4 rows".into())).hint(Some("from 18:42".into())).end(Some(again));
    let body = result("tr-q-opened-grid", HELD_ROWS, line, window, cx);
    let strip = tabs(id, 2, 9)
        .item(refunds())
        .item(ResultItem::new(3, "Held orders").rows(4).as_of("18:42").closable())
        .trailing(end(id, Shown::All, Edit::None, false, cx));
    panel(id, strip, body, cx)
}

/// A write without rows has no tab: Activity says what it did.
fn wrote(cx: &App) -> AnyElement {
    let id = "tr-q-wrote";
    let body = v_flex()
        .size_full()
        .justify_end()
        .child(LogBlock::new(part(id, "a"), REFUNDS).finished("18:40:51").took("8 ms").outcome(MarkKind::Read, "Read").line("4 rows"))
        .child(LogBlock::new(part(id, "b"), CLOSE).finished("18:41:12").took("31 ms").outcome(MarkKind::Committed, "Committed").line("UPDATE 41"))
        .into_any_element();
    panel(id, tabs(id, 0, 2).trailing(end(id, Shown::Nothing, Edit::None, false, cx)), body, cx)
}

/// Statement 3 runs while the first one's rows are in front: they can be used.
fn running(window: &mut Window, cx: &mut App) -> AnyElement {
    let id = "tr-q-running";
    let said = Label::new("Running statement 3…").id(part(id, "said")).text_xs().text_color(cx.theme().muted_foreground).into_any_element();
    let body = result("tr-q-running-grid", HELD_ROWS, took().end(Some(said)), window, cx);
    let strip = tabs(id, 1, 3).running().item(refunds()).item(ResultItem::new(2, "Refund totals").rows(2)).trailing(end(id, Shown::All, Edit::Off, false, cx));
    panel(id, strip, body, cx)
}

/// The panel at the right of the editor.
fn docked(window: &mut Window, cx: &mut App) -> AnyElement {
    let id = "tr-q-docked";
    let body = result("tr-q-docked-grid", HELD_ROWS, took(), window, cx);
    let strip = tabs(id, 1, 9).item(refunds()).hidden(0, 2).trailing(end(id, Shown::All, Edit::Off, false, cx));
    let theme = cx.theme();
    let editor = v_flex()
        .flex_1()
        .min_w_0()
        .p_3()
        .gap_2()
        .overflow_hidden()
        .text_xs()
        .font_family(theme.mono_font_family.clone())
        .child(Label::new(REFUNDS).id(part(id, "sql-1")).truncate())
        .child(Label::new(TOTALS).id(part(id, "sql-2")).truncate());
    h_flex().w_full().items_start().child(editor).child(div().flex_none().w(rems(DOCKED)).child(panel(id, strip, body, cx))).into_any_element()
}

/// Two narrower docks side by side.
fn tight(window: &mut Window, cx: &mut App) -> AnyElement {
    let (id, least) = ("tr-q-tight", "tr-q-least");
    let body = result("tr-q-tight-grid", HELD_ROWS, took(), window, cx);
    let strip = tabs(id, 1, 9).item(refunds()).hidden(0, 2).trailing(end(id, Shown::EditAndCopy, Edit::Off, false, cx));
    let first = panel(id, strip, body, cx);
    let body = result("tr-q-least-grid", HELD_ROWS, took(), window, cx);
    let strip = tabs(least, 1, 9).item(refunds()).hidden(0, 2).trailing(end(least, Shown::InMenu, Edit::Off, false, cx));
    let second = panel(least, strip, body, cx);
    h_flex()
        .w_full()
        .gap_4()
        .items_start()
        .child(div().flex_none().w(rems(TIGHT)).child(first))
        .child(div().flex_none().w(rems(NARROWEST)).child(second))
        .into_any_element()
}

/// Only the bar is left: no rows in sight, so no commands on them.
fn folded(cx: &App) -> AnyElement {
    let id = "tr-q-folded";
    let strip = tabs(id, 1, 9).item(refunds()).item(ResultItem::new(2, "Refund totals").rows(2)).trailing(end(id, Shown::Nothing, Edit::None, true, cx));
    div().w_full().border_1().border_color(cx.theme().border).child(strip).into_any_element()
}

/// The query tab's sections, in order.
pub(super) fn states(window: &mut Window, cx: &mut App) -> Vec<AnyElement> {
    vec![
        section("tr-qs1", "Several results", "the first in front", several(window, cx)),
        section("tr-qs2", "Rows opened from Activity", "read only", opened(window, cx)),
        section("tr-qs3", "Activity in front", "a write without rows", wrote(cx)),
        section("tr-qs4", "Running", "earlier rows in front", running(window, cx)),
        section("tr-qs5", "Docked at the right", "the usual width", docked(window, cx)),
        section("tr-qs6", "Docked, narrower", "Raw and Export in ⋯, then all four", tight(window, cx)),
        section("tr-qs7", "Folded", "only the bar", folded(cx)),
    ]
}
