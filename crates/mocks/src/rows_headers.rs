//! Phase 24: three row families the screens hand-built, each now one library
//! component: the section or group header (`SectionHeader`), the empty state
//! (`EmptyState`) and the loading row (`LoadingRow`, new). One board: every
//! variant side by side, then each in the place it is used.
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. Headers and loading rows are ink and muted ink; the
//!   only colour is an empty state's icon, which takes a tone by meaning
//!   (muted: nothing here, success: ran with nothing to show, danger: failed).
//! - Type: 12 px semibold for a header's title, 12 px muted for what rides on
//!   its right (a count, a total); 13 px for a loading row's words with the
//!   time so far in the code face with tabular figures.
//! - Layout: one inset (0.875 rem) shared by every header and one spinner
//!   rhythm (extra small beside a single line, small beside a headline with
//!   a detail), so a list that mixes them keeps its left edge.
//! - Principles: one bold idea, that a header tells its kind by its mark
//!   (a chevron folds it, a band spans a table, plain just titles); restraint
//!   elsewhere.
//!
//! Reviewed against the defaults it could fall into and revised: (1) a header
//! per screen (five hand-built ones at four sizes and three weights); (2) a
//! flag per site (a `compact` or `small` header): the sites differ in meaning,
//! so the API takes meaning (fold, band), never a size; (3) a spinner colour
//! per place (primary here, muted there): one muted spinner, the words carry
//! the weight.

use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window, div, prelude::FluentBuilder as _, rems};
use jnana_ui::system::{EmptyState, Keycap, LoadingRow, SectionHeader, Tone};
use jnana_ui::AppIcon;

use crate::{Board, EntryPoint};

/// Where each piece is shown. All exist today: the board changes what they
/// look like, never how they are reached.
const OPENS: &[EntryPoint] = &[
    EntryPoint { place: "⌘K: the connections list's group headings and its \"no connections match\" help", opens: "the palette's header and its empty state with keycaps", new: false },
    EntryPoint { place: "⌘K: scanning for connections to import", opens: "the loading row with its detail and the places looked in", new: false },
    EntryPoint { place: "the Start page: a connection group's heading", opens: "the foldable header (click folds it; right-click keeps Rename, Ungroup, Delete)", new: false },
    EntryPoint { place: "the Start page: \"Checking localhost and Docker…\"", opens: "the loading row with its detail", new: false },
    EntryPoint { place: "the Connections popover on a query tab: its two section heads", opens: "the plain header with its meta", new: false },
    EntryPoint { place: "the new connection dialog: Recent hosts", opens: "the plain header over the host list", new: false },
    EntryPoint { place: "Where Jnana looks (import from other tools): a place's group", opens: "the band header across the table", new: false },
    EntryPoint { place: "a result grid with no rows, or a filter that matches none", opens: "the empty state, with Clear filters when a filter is the cause", new: false },
    EntryPoint { place: "a statement that ran without a grid, or failed", opens: "the empty state with a success or danger icon", new: false },
    EntryPoint { place: "the Database tree and its inspector while they load", opens: "the loading row", new: false },
    EntryPoint { place: "a query tab while a statement waits", opens: "the loading row with its time so far, inside the waiting card", new: false },
];

pub const ROWS_HEADERS: Board = Board {
    id: "rows-headers-empty-loading",
    phase: "24",
    title: "Rows: section headers, empty states and loading rows",
    note: "Three families the screens hand-built, each now one library component. Each section shows every variant, then the places it is used. \
           Header (SectionHeader): title in 12 px semibold, quiet words on the right (a count or a total); foldable (chevron before the title, the whole header clicks, hover tint); band (muted fill and a rule above, across a table). One inset, 0.875 rem. \
           Empty state (EmptyState): centred icon, title, one line, one action; inline for a row of a list; the icon's tone says what the emptiness means (muted, success, danger); the line may hold keycaps. \
           Loading row (LoadingRow, new): a muted spinner and words; a detail line beneath makes the words a headline (medium, ink) and the spinner small; the time so far sits on the right in the code face. \
           Stays a screen concern, on purpose: (1) the Connections list's group row (explorer): a drag target, renamed in place and selectable, so it owns states a header does not; (2) its \"Empty. Drag connections here.\" row: a drop target with no icon; (3) the terminal's welcome text: a transcript with its own margin, not a placeholder; (4) the scan strip's Stop button and progress bar, and the waiting card's Cancel row: they are the strip's and the card's, the loading row is the line inside. \
           What shifts visibly (old to new): \
           Headers: palette group, fixed 1.6 rem tall with the title on the bottom edge and 0.53 rem inset, to natural height with the 0.875 rem inset (title 12 px semibold ink, meta muted: same). Start page group, a ▸/▾ text glyph with a 0.75 rem slot and a medium-weight title with the count after it, to a chevron icon, a semibold title and the count on the right; groupless \"No group\" keeps no chevron. Connections popover heads, 12 px medium muted both sides with 0.4 rem inset, to semibold ink title and muted meta. New connection dialog's Recent hosts, 12 px regular muted, to semibold ink. Where Jnana looks, a muted band with 0.75 rem inset and border above, to the same band at 0.875 rem. The library's own heading (agent boards) goes from 13 px to 12 px semibold. \
           Empty states: grid no-results, 20 px icon above a title and a line, now the library's centred state (kit icon tile, same words; the plain no-rows icon changes from the inbox to the table). Output pane's \"nothing to show\" text, one muted 13 px line, to the centred state with an icon above a semibold title. Outcome line (icon then sentence side by side, status-coloured icon), to the centred state with the icon above the sentence and the same tone. Palette no-matches, a left-aligned text block with keycaps, to the inline state with a search icon and the same text and keycaps. \
           Loading: explorer tree, inspector and tree-search rows, 13 px muted words beside an extra small spinner at 0.5 rem and 0.75 rem padding, to the same words with 0.5 rem padding (inspector 0.75 to 0.5). Start page scan, a small spinner and a medium 13 px title with a muted hint, to the same, as the row inside the panel (the progress bar stays the panel's). Waiting card, a primary-colour spinner and a 13 px semibold title with the time in the code face, to a muted spinner, a medium ink title and the time on the right. Palette scan strip, a medium 12 px title with muted \"· lead\" on the same line, to a 13 px headline with the lead beneath it and the count on the right as the time.",
    entry_points: OPENS,
    size: (760., 2500.),
    root: "rows-headers-empty-loading",
    render: rows_headers,
};

/// A variant in its own bordered frame, with its name beneath it.
fn cell(id: &'static str, width: f32, height: Option<f32>, caption: &'static str, content: impl IntoElement, cx: &App) -> AnyElement {
    let theme = cx.theme();
    v_flex()
        .flex_none()
        .w(rems(width))
        .gap_1p5()
        .child(
            // Its own id, so that the same component in two cells doesn't
            // give two nodes one id.
            div()
                .id(SharedString::from(format!("{id}-cell")))
                .w_full()
                .when_some(height, |d, h| d.h(rems(h)))
                .overflow_hidden()
                .border_1()
                .border_color(theme.border)
                .rounded(theme.radius)
                .child(content),
        )
        .child(Label::new(caption).id(SharedString::from(format!("{id}-caption"))).text_xs().text_color(theme.muted_foreground))
        .into_any_element()
}

/// A wrapping line of cells.
fn line(cells: Vec<AnyElement>) -> AnyElement {
    h_flex().w_full().px_4().py_2().gap_4().items_start().flex_wrap().children(cells).into_any_element()
}

fn headers(cx: &App) -> Vec<AnyElement> {
    vec![
        cell("hdr-plain", 20., None, "Title", SectionHeader::new("hdr-plain", "Recent hosts"), cx),
        cell("hdr-meta", 20., None, "With meta", SectionHeader::new("hdr-meta", "Open connections").meta("2 of 5"), cx),
        cell("hdr-open", 20., None, "Foldable, open", SectionHeader::new("hdr-open", "Staging").meta("3").foldable(false, |_, _, _| {}), cx),
        cell("hdr-folded", 20., None, "Foldable, folded", SectionHeader::new("hdr-folded", "Staging").meta("3").foldable(true, |_, _, _| {}), cx),
        cell("hdr-band", 20., None, "Band", SectionHeader::new("hdr-band", "Found on this machine").meta("2").band(), cx),
    ]
}

fn headers_used(cx: &App) -> Vec<AnyElement> {
    vec![
        cell("used-palette", 20., None, "Palette: a group of connections", SectionHeader::new("used-palette", "Open connections").meta("⌘⌃1–9"), cx),
        cell(
            "used-start",
            20.,
            None,
            "Start page: a group that folds",
            v_flex()
                .child(SectionHeader::new("used-start-group", "Staging").meta("3").foldable(false, |_, _, _| {}))
                .child(Label::new("shop-staging").id("used-start-row-1").px_4().py_1())
                .child(Label::new("billing-staging").id("used-start-row-2").px_4().py_1())
                .child(SectionHeader::new("used-start-folded", "Production").meta("2").foldable(true, |_, _, _| {})),
            cx,
        ),
        cell(
            "used-pool",
            20.,
            None,
            "Connections popover: two heads",
            v_flex()
                .child(SectionHeader::new("used-pool-queries", "Query connections").meta("2 of 4"))
                .child(Label::new("orders · idle").id("used-pool-row").px_4().py_1())
                .child(SectionHeader::new("used-pool-ui", "Interface").meta("1")),
            cx,
        ),
        cell(
            "used-pickers",
            20.,
            None,
            "New connection: recent hosts",
            v_flex().child(SectionHeader::new("used-pickers", "Recent hosts")).child(Label::new("db.internal.example").id("used-pickers-row").px_4().py_1()),
            cx,
        ),
        cell(
            "used-places",
            20.,
            None,
            "Where Jnana looks: a band",
            v_flex()
                .child(SectionHeader::new("used-places", "Found on this machine").meta("2").band())
                .child(Label::new("DBeaver · ~/.local/share/DBeaverData").id("used-places-row").px_4().py_1()),
            cx,
        ),
    ]
}

fn empties(cx: &App) -> Vec<AnyElement> {
    vec![
        cell("empty-plain", 17., Some(13.), "Nothing here", EmptyState::new("empty-plain", AppIcon::Table, "No rows").description("The query ran and returned nothing."), cx),
        cell(
            "empty-action",
            17.,
            Some(13.),
            "With its one action",
            EmptyState::new("empty-action", AppIcon::Filter, "No rows match the filters")
                .description("2 filters are on.")
                .action("empty-action-button", "Clear filters", |_, _, _| {}),
            cx,
        ),
        cell(
            "empty-success",
            17.,
            Some(13.),
            "Success: ran, nothing to show",
            EmptyState::new("empty-success", AppIcon::Success, "Updated 12 rows").description("No result grid for this statement.").tone(Tone::Success),
            cx,
        ),
        cell(
            "empty-danger",
            17.,
            Some(13.),
            "Danger: failed",
            EmptyState::new("empty-danger", AppIcon::Error, "The statement failed").description("relation \"refunds\" does not exist").tone(Tone::Danger),
            cx,
        ),
        cell(
            "empty-inline",
            17.,
            None,
            "Inline, a row of a list",
            EmptyState::new("empty-inline", AppIcon::Agent, "No agent here").description("What an agent does on these connections shows here.").inline(),
            cx,
        ),
        cell(
            "empty-rich",
            17.,
            None,
            "Inline, keycaps in the line",
            EmptyState::new("empty-rich", AppIcon::Search, "Nothing matches “ordres”").inline().rich_description(
                h_flex().gap_1().items_center().flex_wrap().child(Label::new("Press").id("empty-rich-press")).child(Keycap::chord("backspace")).child(Label::new("to search everything.").id("empty-rich-rest")),
            ),
            cx,
        ),
    ]
}

fn empties_used(cx: &App) -> Vec<AnyElement> {
    vec![
        cell(
            "used-grid",
            22.,
            Some(13.),
            "Grid: a filter matched nothing",
            EmptyState::new("used-grid", AppIcon::Filter, "No rows match the filters")
                .description("Clear a filter to see rows again.")
                .action("used-grid-clear", "Clear filters", |_, _, _| {}),
            cx,
        ),
        cell(
            "used-palette-empty",
            22.,
            None,
            "Palette: no matches, with help",
            EmptyState::new("used-palette-empty", AppIcon::Search, "No tables match “ordres” in shop").inline().rich_description(
                h_flex()
                    .gap_1()
                    .items_center()
                    .flex_wrap()
                    .child(Label::new("Start with").id("used-palette-start"))
                    .child(Keycap::text("?"))
                    .child(Label::new("to see the prefixes.").id("used-palette-prefixes")),
            ),
            cx,
        ),
    ]
}

fn loadings(cx: &App) -> Vec<AnyElement> {
    vec![
        cell("load-plain", 17., None, "Words", LoadingRow::new("Loading tables…"), cx),
        cell("load-detail", 17., None, "With a detail", LoadingRow::new("Checking localhost and Docker…").detail("Ports 5432, 3306 and 1521"), cx),
        cell("load-elapsed", 17., None, "With the time so far", LoadingRow::new("Waiting for the server…").elapsed("0:07"), cx),
        cell("load-both", 17., None, "Detail and time", LoadingRow::new("Running the statement").detail("Cancel with Esc").elapsed("0:07"), cx),
    ]
}

fn loadings_used(cx: &App) -> Vec<AnyElement> {
    vec![
        cell("used-tree", 17., None, "Database tree", LoadingRow::new("Loading tables…"), cx),
        cell("used-inspector", 17., None, "Inspector", LoadingRow::new("Loading columns…"), cx),
        cell("used-scan", 22., None, "Start page: the scan", LoadingRow::new("Checking localhost and Docker…").detail("Ports 5432, 3306 and 1521, and running containers"), cx),
        cell("used-strip", 22., None, "Palette: importing", LoadingRow::new("Finding and importing").detail("DBeaver, pgAdmin, DataGrip").elapsed("3 of 7 places"), cx),
        cell("used-waiting", 22., None, "Query tab: waiting card", LoadingRow::new("Waiting for the server").detail("The statement is running on shop").elapsed("0:12"), cx),
    ]
}

fn rows_headers(_: &mut Window, cx: &mut App) -> AnyElement {
    let cx: &App = cx;
    v_flex()
        .id(ROWS_HEADERS.root)
        .w_full()
        .child(SectionHeader::new("rows-headers-header", "Section header").meta("12 px semibold, one inset"))
        .child(line(headers(cx)))
        .child(line(headers_used(cx)))
        .child(SectionHeader::new("rows-empty-header", "Empty state").meta("the icon's tone says what it means"))
        .child(line(empties(cx)))
        .child(line(empties_used(cx)))
        .child(SectionHeader::new("rows-loading-header", "Loading row").meta("muted spinner, words, detail, time"))
        .child(line(loadings(cx)))
        .child(line(loadings_used(cx)))
        .test_support()
        .into_any_element()
}
