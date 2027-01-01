//! Phase 24: two more families the screens hand-built, each now one library
//! component (a third and fourth in the same pass): the hairline band inside
//! a panel (`Band`, with the muted note `Caption`) and the one-of-a-few
//! switch (`SegmentedChoice`). One board: every variant side by side, then
//! each in the place it is used.
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. A band is a hairline and, when asked, the muted fill
//!   or a tone's one tint; the switch is the kit's track with the chosen
//!   option raised. Ink is the foreground, small words are muted ink.
//! - Type: 12 px for everything a band holds when it is a caption strip, 12 px
//!   muted for a Caption; the switch's words take the kit's own size.
//! - Layout: one inset (0.75 rem) for every band, the bar's height for a
//!   header, and a strip as tall as its words plus 0.375 rem above and
//!   below; a switch is as wide as its options or fills its row.
//! - Principles: one bold idea, that a band is told by where its hairline
//!   falls (under a header, under a sub-header, over a footer), so a panel's
//!   three strips read as one family; restraint elsewhere.
//!
//! Reviewed against the defaults it could fall into and revised: (1) a band
//! per screen with its own padding (the 40 sites differ by a few pixels and
//! no meaning); (2) two components, a plain divider and a filled caption
//! strip: they share the hairline, inset and place and differ by a fill, so
//! they are one component with a flag (library rule 7); (3) a size per
//! switch (xsmall in two bars, default in the dialog): the sites differ in
//! what they hold, so the API takes options and `fill()`, never a size.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window, div, rems,
};
use jnana_ui::system::{Band, Caption, SectionHeader, SegmentedChoice, Tone};

use crate::{Board, EntryPoint};

/// Where each piece is shown. All exist today: the board changes what they
/// look like, never how they are reached.
const OPENS: &[EntryPoint] = &[
    EntryPoint { place: "the Database tree's inspector: its header, its \"Stays on\" strip, its columns head and its DDL and index footers", opens: "the bands: a header, a filled sub-header, a footer", new: false },
    EntryPoint { place: "a query tab: the connection, transaction and result notices under the tab bar", opens: "the tinted sub-headers (primary, warning, danger)", new: false },
    EntryPoint { place: "a terminal tab: the agent line, a block's header, its note and the settings page's footer", opens: "the header, sub-header and footer bands", new: false },
    EntryPoint { place: "the terminal's Show as bar (a table block's Show as menu)", opens: "the segmented choice in a filled sub-header, with Copy at its end", new: false },
    EntryPoint { place: "the new connection dialog: its header, its footer with \"Enter to connect · Esc to close\"", opens: "the header band, the footer band and the caption", new: false },
    EntryPoint { place: "the new connection dialog: the Engine and Environment choices", opens: "the segmented choice, full width and fit to its words", new: false },
    EntryPoint { place: "a table tab's bar: the Pills | SQL switch", opens: "the segmented choice with icons", new: false },
    EntryPoint { place: "a table tab's filter popover: \"Where All of | Any of these conditions\"", opens: "the segmented choice in a line of words", new: false },
    EntryPoint { place: "⌘K: the footer line of the palette and its search row", opens: "the plain footer and header bands", new: false },
];

pub const BANDS_NOTES_SEGMENTS: Board = Board {
    id: "bands-notes-segments",
    phase: "24",
    title: "Bands, the note under a control and the segmented choice",
    note: "Two families the screens hand-built, now library components. Each section shows every variant, then the places it is used. \
           Band: a strip across a panel with one hairline, one inset (0.75 rem). Header: the bar's height at least, hairline under it. Sub-header: under the header, hairline under it. Footer: last strip, hairline over it. Plain (the panel's surface shows through), filled (muted fill, 12 px muted words: a caption strip) or tinted by a tone (warning, info, danger). One component with a flag: the hairline, inset and place are the same, only the fill differs. \
           Caption: one line of 12 px muted words for a note that has no field (the library's FormField hint and SectionHeader were checked: a hint belongs to a labelled control and a header is a title, so neither fits). \
           Segmented choice: the kit's segmented track with the chosen option raised; words, or an icon named by its words. As wide as its options; fill() spans the row and shares the spare width. \
           Stays a screen concern, on purpose: (1) the found-strip on the connection form (a rounded card with its own mark and a link: a card, not a band across a panel); (2) the DBeaver import table's head row and the places table's header (a head row inside a rounded bordered table: it clips to the table's corners, and SectionHeader's band already covers a heading across a table); (3) the palette's scope row (a row with a keycap tile and a description, not a strip); (4) the terminal's rule under a table's headings (a character-grid rule, drawn in the transcript); (5) the terminal block and agent-line rules between blocks (a divider between content, inside a transcript); (6) the settings page's per-setting row rule (a list row, SettingRow's job); (7) the inspector's per-column and per-index block rules (rows of a list). \
           What shifts visibly (old to new): \
           Header: inspector header 0.75 rem start inset and 0.375 rem end inset, to 0.75 rem both ends (its Close and menu buttons keep their own size; height stays 32 px); dialog header 56 px tall with a 20 px start inset, to the bar's 32 px at least with a 12 px inset; terminal block header (32 px) on the title-bar fill, to the same height on the plain surface and a 12 px inset in place of 16 px; palette search row 36 px, to 32 px. \
           Sub-header: inspector \"Stays on\" strip, sidebar-accent fill with 12 px words, to the muted fill; query tab notices 34 or 40 px fixed height on a primary, warning or danger tint, to the tint at the words' height plus 6 px above and below, border from the border colour to the tone's line, a 12 px inset as before (a two-line notice grows with its words); terminal Show as bar 6 px inset and 4 px padding on the muted fill, to 12 px and 6 px on the muted fill. \
           Footer: dialog footer 60 px minimum with a 20 px inset and 10 px vertical padding, to the buttons' height plus 12 px with a 12 px inset (the buttons keep their size); the terminal settings footer 48 px tall, to the content plus 12 px; palette footer on the sidebar fill, to plain; inspector DDL and index footers 10 px vertical padding, to 6 px. \
           Caption: dialog note \"Enter to connect · Esc to close\" 14 px, to 12 px; dialog hints (style.rs) 12 px muted, unchanged. \
           Segmented choice: the table bar's Pills | SQL and the filter popover's All of | Any of, two ghost buttons on a muted track at 24 px, to the kit's segmented track at 28 px (icons keep their tooltips as names; All of | Any of keeps its words); the Show as bar, outline and ghost buttons side by side with a Copy button, to the same track with the words as options; the dialog's two (Connect by, Environment) keep the kit's track, the same code now one component with fill() for the full-width one.",
    entry_points: OPENS,
    size: (760., 2200.),
    root: "bands-notes-segments",
    render: bands_notes_segments,
};

/// A variant in its own bordered frame, with its name beneath it.
fn cell(id: &'static str, width: f32, caption: &'static str, content: impl IntoElement, cx: &App) -> AnyElement {
    let theme = cx.theme();
    v_flex()
        .flex_none()
        .w(rems(width))
        .gap_1p5()
        .child(div().w_full().overflow_hidden().border_1().border_color(theme.border).rounded(theme.radius).child(content))
        .child(Label::new(caption).id(SharedString::from(format!("{id}-caption"))).text_xs().text_color(theme.muted_foreground))
        .into_any_element()
}

/// A wrapping line of cells.
fn line(cells: Vec<AnyElement>) -> AnyElement {
    h_flex().w_full().px_4().py_2().gap_4().items_start().flex_wrap().children(cells).into_any_element()
}

/// Words with an id of their own, in the ink the strip gives them.
fn w(id: &'static str, text: &'static str) -> Label {
    Label::new(text).id(id)
}

fn title(id: &'static str, text: &'static str) -> Label {
    Label::new(text).id(id).text_sm().font_weight(FontWeight::SEMIBOLD)
}

fn body(id: &'static str, text: &'static str) -> AnyElement {
    div().px_3().py_2().child(Label::new(text).id(id).text_xs()).into_any_element()
}

fn bands(cx: &App) -> Vec<AnyElement> {
    vec![
        cell("band-header", 22., "Header: the bar's height, hairline under", v_flex().child(Band::header("band-header").child(title("band-header-t", "shop_orders")).child(w("band-header-m", "12 columns"))).child(body("band-header-b", "Content")), cx),
        cell(
            "band-sub",
            22.,
            "Sub-header: hairline under, plain",
            v_flex().child(Band::sub_header("band-sub").child(w("band-sub-t", "Showing the last 100 rows"))).child(body("band-sub-b", "Content")),
            cx,
        ),
        cell(
            "band-filled",
            22.,
            "Sub-header, filled: a caption strip",
            v_flex().child(Band::sub_header("band-filled").filled().child(w("band-filled-t", "Stays on shop_orders, whatever tab is in front."))).child(body("band-filled-b", "Content")),
            cx,
        ),
        cell(
            "band-warning",
            22.,
            "Sub-header, tinted: warning",
            v_flex().child(Band::sub_header("band-warning").tone(Tone::Warning).child(w("band-warning-t", "This connection is Production."))).child(body("band-warning-b", "Content")),
            cx,
        ),
        cell(
            "band-info",
            22.,
            "Sub-header, tinted: info",
            v_flex().child(Band::sub_header("band-info").tone(Tone::Info).child(w("band-info-t", "Transaction open: 2 statements"))).child(body("band-info-b", "Content")),
            cx,
        ),
        cell(
            "band-danger",
            22.,
            "Sub-header, tinted: danger",
            v_flex().child(Band::sub_header("band-danger").tone(Tone::Danger).child(w("band-danger-t", "The statement failed"))).child(body("band-danger-b", "Content")),
            cx,
        ),
        cell(
            "band-footer",
            22.,
            "Footer: hairline over, plain",
            v_flex().child(body("band-footer-b", "Content")).child(Band::footer("band-footer").child(w("band-footer-t", "Enter to connect")).child(div().flex_1()).child(Button::new("band-footer-b1").outline().small().label("Cancel"))),
            cx,
        ),
        cell(
            "band-footer-filled",
            22.,
            "Footer, filled",
            v_flex().child(body("band-footer-filled-b", "Content")).child(Band::footer("band-footer-filled").filled().child(w("band-footer-filled-t", "2 of 5 shown"))),
            cx,
        ),
    ]
}

fn captions(cx: &App) -> Vec<AnyElement> {
    vec![
        cell("note-alone", 22., "Caption", div().p_3().child(Caption::new("note-alone", "Enter to connect · Esc to close")), cx),
        cell(
            "note-wrapped",
            22.,
            "Caption, wrapping",
            div().p_3().child(Caption::new("note-wrapped", "Jnana keeps the password in the system keychain, never in the connection file, and asks again if it changes.")),
            cx,
        ),
        cell(
            "note-in-footer",
            22.,
            "Caption in a footer band",
            Band::footer("note-in-footer-band").child(Caption::new("note-in-footer", "Enter to connect · Esc to close")),
            cx,
        ),
    ]
}

fn segments(cx: &App) -> Vec<AnyElement> {
    vec![
        cell("seg-fit", 22., "Fit to its words, one chosen", h_flex().p_3().child(SegmentedChoice::new("seg-fit", 0, |_, _, _| {}).option("Development").option("Staging").option("Production")), cx),
        cell("seg-fill", 22., "Filled: spans the row", div().p_3().child(SegmentedChoice::new("seg-fill", 1, |_, _, _| {}).option("Host").option("URL").option("File").fill()), cx),
        cell(
            "seg-icons",
            22.,
            "Icons, named by their words",
            h_flex().p_3().child(
                SegmentedChoice::new("seg-icons", 0, |_, _, _| {})
                    .icon_option("Pills", gpui_kit::assets::IconName::Pill)
                    .icon_option("SQL", gpui_kit::assets::IconName::Code),
            ),
            cx,
        ),
        cell(
            "seg-last",
            22.,
            "The last option chosen",
            h_flex().p_3().child(SegmentedChoice::new("seg-last", 5, |_, _, _| {}).option("Table").option("CSV").option("TSV").option("Raw").option("JSON").option("Summary")),
            cx,
        ),
    ]
}

fn used(cx: &App) -> Vec<AnyElement> {
    vec![
        cell(
            "used-inspector",
            24.,
            "Inspector: header, then the Stays on strip",
            v_flex()
                .child(Band::header("used-inspector-head").child(title("used-inspector-name", "shop_orders")).child(div().flex_1()).child(w("used-inspector-meta", "table · 12 columns")))
                .child(
                    Band::sub_header("used-inspector-strip")
                        .filled()
                        .child(w("used-inspector-stays", "Stays on shop_orders"))
                        .child(div().flex_1())
                        .child(Button::new("used-inspector-follow").link().xsmall().label("Follow tabs")),
                )
                .child(body("used-inspector-body", "Columns")),
            cx,
        ),
        cell(
            "used-dialog",
            24.,
            "New connection: header and footer",
            v_flex()
                .child(Band::header("used-dialog-head").child(title("used-dialog-title", "New connection")).child(div().flex_1()).child(Button::new("used-dialog-close").ghost().small().label("Close")))
                .child(body("used-dialog-body", "Engine, host, user"))
                .child(
                    Band::footer("used-dialog-foot")
                        .child(div().flex_1().child(Caption::new("used-dialog-note", "Enter to connect · Esc to close")))
                        .child(Button::new("used-dialog-cancel").outline().small().label("Cancel")),
                ),
            cx,
        ),
        cell(
            "used-notice",
            24.,
            "Query tab: a notice under the tab bar",
            v_flex()
                .child(Band::sub_header("used-notice-band").tone(Tone::Warning).child(w("used-notice-text", "Production: statements wait for Commit.")).child(div().flex_1()).child(Button::new("used-notice-btn").ghost().xsmall().label("Commit")))
                .child(body("used-notice-body", "Editor")),
            cx,
        ),
        cell(
            "used-showas",
            24.,
            "Terminal: the Show as bar",
            v_flex()
                .child(
                    Band::sub_header("used-showas-bar")
                        .filled()
                        .child(SegmentedChoice::new("used-showas", 0, |_, _, _| {}).option("Table").option("CSV").option("TSV").option("Raw").option("JSON").option("Summary"))
                        .child(div().flex_1())
                        .child(Button::new("used-showas-copy").outline().xsmall().label("Copy")),
                )
                .child(body("used-showas-body", "id,total\n1,12.50")),
            cx,
        ),
        cell(
            "used-table-bar",
            24.,
            "Table tab: Pills | SQL at the bar's end",
            Band::header("used-table-bar-band")
                .child(w("used-table-bar-t", "shop.orders"))
                .child(div().flex_1())
                .child(Button::new("used-table-bar-run").primary().small().label("Run"))
                .child(SegmentedChoice::new("used-table-bar-view", 0, |_, _, _| {}).icon_option("Pills", gpui_kit::assets::IconName::Pill).icon_option("SQL", gpui_kit::assets::IconName::Code)),
            cx,
        ),
        cell(
            "used-filter",
            24.,
            "Filter popover: Where All of | Any of",
            div().p_3().child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(Caption::new("used-filter-where", "Where"))
                    .child(SegmentedChoice::new("used-filter-match", 1, |_, _, _| {}).option("All of").option("Any of"))
                    .child(Caption::new("used-filter-tail", "these conditions")),
            ),
            cx,
        ),
        cell(
            "used-forms",
            24.,
            "Dialog: Connect by (fill) and Environment (fit)",
            v_flex()
                .gap_3()
                .p_3()
                .child(SegmentedChoice::new("used-forms-by", 0, |_, _, _| {}).option("Host").option("URL").fill())
                .child(h_flex().child(SegmentedChoice::new("used-forms-env", 2, |_, _, _| {}).option("Development").option("Staging").option("Production"))),
            cx,
        ),
    ]
}

fn bands_notes_segments(_: &mut Window, cx: &mut App) -> AnyElement {
    let cx: &App = cx;
    v_flex()
        .id(BANDS_NOTES_SEGMENTS.root)
        .w_full()
        .child(SectionHeader::new("bns-band-header", "Band").meta("one hairline, one inset"))
        .child(line(bands(cx)))
        .child(SectionHeader::new("bns-note-header", "Caption").meta("12 px muted"))
        .child(line(captions(cx)))
        .child(SectionHeader::new("bns-seg-header", "Segmented choice").meta("fit to its options, or fill()"))
        .child(line(segments(cx)))
        .child(SectionHeader::new("bns-used-header", "In the places they are used").meta("old sites, one component"))
        .child(line(used(cx)))
        .test_support()
        .into_any_element()
}
