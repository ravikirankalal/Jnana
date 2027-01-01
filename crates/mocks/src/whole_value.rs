//! Board `whole-value`: reading the whole value of the selected cell, and
//! typing into one that is too long for its cell, in one place: a panel docked
//! under the rows (the user: "there is no way to view the cells with a really
//! long amount of text in the result table at all. And while editing these
//! cells with long text is also kind of misbehaving").
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. Typed into, the value has the open cell's marks: the
//!   accent ring, amber for changed, violet for an agent's.
//! - Type: the value in the font its cell has; laid-out JSON in the code face.
//! - Layout: under the rows, across their whole width. Long text is read in
//!   long lines, the rows stay in sight to walk through, and the place at the
//!   right keeps Table details. The panel is the one a table's Activity had.
//! - One idea: one place for a long value, read or typed into. A short value
//!   stays in its cell.
//!
//! Reviewed against the defaults it could fall into: a dialog hides the rows
//! and must be closed for each value; a tooltip can't be scrolled or copied
//! from; rows that grow with their text push the others away; a field floating
//! over the grid is what misbehaves today.
//!
//! Not here: the panel (`jnana_ui::system::DockedPanel`), the value in it
//! (`WholeValue`), a short value typed in its cell (board `cell-editing`) and
//! the line under the rows (`BottomLine`); the grid is the query crate's, drawn
//! here.

use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window, div, prelude::FluentBuilder as _, px, rems,
};
use jnana_ui::AppIcon;
use jnana_ui::system::{BottomLine, DockedPanel, EmptyState, IconButton, Tone, WholeValue, docked_split};

use crate::connection_form::part;
use crate::{Board, EntryPoint};

pub const WHOLE_VALUE: Board = Board {
    id: "whole-value",
    phase: "42",
    title: "A long value in full, read and typed into",
    note: "The panel under the rows shows the selected cell's whole value and follows the selection. A value too long for its cell is typed into there. A cut cell ends in … and, selected or under the pointer, offers it.",
    entry_points: &[
        EntryPoint { place: "⇧↵ (Shift+Enter) on a selected cell, in any grid; again to close", opens: "the panel; the keyboard stays in the rows, so the arrows go on through them. Free there today (while typing in a cell it still goes to the cell above). Space is not free: in edit mode it types over the cell", new: true },
        EntryPoint { place: "double click on a cut cell, in a grid not being edited", opens: "the panel (a grouped row still opens its rows)", new: true },
        EntryPoint { place: "the button at a cut cell's end, selected or under the pointer", opens: "the panel on that cell", new: true },
        EntryPoint { place: "right-click on a cell, and ⇧F10: \"Show whole value\", over \"Copy value\"", opens: "the panel on that cell", new: true },
        EntryPoint { place: "palette and menu bar (View): \"Show whole value\"", opens: "as ⇧↵", new: true },
        EntryPoint { place: "↵ or F2 on a cell, or a double click, in edit mode", opens: "a short value in its cell, as today; one of several lines or over 80 characters in the panel, the cursor at its end", new: true },
        EntryPoint { place: "a line break pasted or typed (⌥↵) into an open cell", opens: "what was typed goes on in the panel", new: true },
        EntryPoint { place: "↵ on a cell while the panel is open, in a grid not being edited; or a click in the panel", opens: "the keyboard goes into the value, to select and scroll", new: true },
        EntryPoint { place: "typing in the panel: ↵ (also ⇧↵, ⌥↵) and ⌘↵", opens: "a new line; keep, and back to the cell with the panel open (⌘↵ and ⌘⇧↵ run nothing there). A number, date or true/false value: ↵ keeps and goes down, as in its cell", new: true },
        EntryPoint { place: "typing in the panel: Tab, ⇧Tab, Esc, ⌘⇧N", opens: "the cell's own keys: keep and go right, left; take back; NULL", new: false },
        EntryPoint { place: "⌘C on a cell, and Copy value in the panel", opens: "copies the whole value, as today, never the laid-out one", new: false },
        EntryPoint { place: "Esc in the panel while reading, or its ×", opens: "closes it; the keyboard goes back to the rows", new: false },
    ],
    size: (1320., 2840.),
    root: "whole-value",
    render,
};

const LINE: &str = "Leave at the side door of the warehouse on the canal side and ring twice; if nobody answers, the neighbours at number 14 take parcels until six. The driver of last week left it at the front, where it was rained on, so please note the door in the route and send the customer a message with a photo as soon as it has been handed over.";
const LINES: &[&str] = &["Leave at the side door and ring twice.", "", "If nobody answers:", "- number 14 takes parcels until six", "- else call Asha, +31 6 0000 0000"];
const EDITED: &[&str] = &["Leave at the side door and ring twice.", "", "If nobody answers:", "- number 14 takes parcels until eight"];
const JSON: &str = r#"{"gift":true,"wrap":"blue","notes":["ring twice","side door"],"address":{"city":"Utrecht","zip":"3511 AB"},"weight":12.50}"#;
const JSON_LAID_OUT: &[&str] = &["{", "  \"gift\": true,", "  \"wrap\": \"blue\",", "  \"notes\": [", "    \"ring twice\",", "    \"side door\"", "  ],", "  \"address\": {"];
const BYTES: &str = "0x89504E470D0A1A0A0000000D4948445200000080000000800806000000C33E61CB000000017352474200AECE1CE90000000467414D410000B18F0BFC6105000000097048597300000EC300000EC301C76FA8640000";

fn key(id: &str, what: &str) -> SharedString {
    format!("{id}-{what}").into()
}

fn count(text: &str) -> String {
    format!("{} characters", text.chars().count())
}

fn count_lines(lines: &[&str]) -> String {
    format!("{} lines, {} characters", lines.len(), lines.join("\n").chars().count())
}

/// The value as the panel's field draws it, a line of its own for each line;
/// `caret` while it is typed into.
fn written(id: &str, lines: &[&'static str], caret: bool, cx: &App) -> AnyElement {
    let last = lines.len().saturating_sub(1);
    let drawn = lines.iter().enumerate().map(|(n, line)| {
        let part = key(id, &format!("line-{n}"));
        if !(caret && n == last) {
            return div().min_w_0().min_h(rems(1.25)).child(Label::new(*line).id(part)).into_any_element();
        }
        // Word by word, so that the caret stands right after the last one
        // wherever the line wraps.
        let bar = div().flex_none().w(px(1.)).h(rems(0.9)).bg(cx.theme().foreground);
        h_flex()
            .id(part)
            .test_support()
            .aria_label(*line)
            .w_full()
            .min_h(rems(1.25))
            .flex_wrap()
            .items_center()
            .children(line.split_inclusive(' ').map(|word| div().flex_none().child(word)))
            .child(bar)
            .into_any_element()
    });
    v_flex().w_full().children(drawn).into_any_element()
}

/// The field's own scrollbar, where the value goes on below: as the kit draws
/// it, in the room its text field keeps free at the lines' ends.
fn scrolls(content: AnyElement, cx: &App) -> AnyElement {
    let thumb = div().absolute().right(px(4.)).top(px(4.)).w(px(6.)).h(rems(3.2)).rounded_full().bg(cx.theme().muted_foreground.opacity(0.4));
    div().relative().size_full().pr(px(12.)).child(content).child(thumb).into_any_element()
}

fn copy(id: &str) -> IconButton {
    IconButton::in_bar(key(id, "copy"), AppIcon::Copy, "Copy value")
}

fn panel(id: &str, column: &'static str, context: impl Into<SharedString>) -> DockedPanel {
    DockedPanel::new(key(id, "panel"), column).context(context).on_close(|_, _| {})
}

/// The value column's name, and what its three cells show; the second is
/// selected.
struct Cells {
    name: &'static str,
    shown: [&'static str; 3],
    /// The value column's font is the code face.
    code: bool,
    /// The selected cell's value differs from the server's.
    changed: bool,
    /// The selected cell is cut: it offers the whole value.
    cut: bool,
}

const NOTES: Cells = Cells { name: "note", shown: ["gift", "Leave at the side door of the wareho…", "NULL"], code: false, changed: false, cut: true };

/// The grid: id, customer, and the value column, `wide` rem wide.
fn grid(id: &str, cells: &Cells, wide: f32, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let number = |shown: SharedString| h_flex().flex_none().w(rems(2.4)).pr(rems(0.6)).justify_end().text_color(theme.muted_foreground).child(shown);
    let slot = |width: f32| h_flex().relative().flex_none().h_full().w(rems(width)).px(rems(0.6)).items_center().overflow_hidden();
    let header = h_flex()
        .w_full()
        .h(rems(1.9))
        .bg(theme.table_head)
        .text_color(theme.table_head_foreground)
        .border_b_1()
        .border_color(theme.border)
        .child(number("#".into()))
        .child(slot(4.).justify_end().child("id"))
        .child(slot(7.5).child("customer"))
        .child(slot(wide).child(cells.name));
    let people = [("5001", "Asha Rao"), ("5002", "Ben Ito"), ("5003", "Chen Wei")];
    let rows = people.into_iter().zip(cells.shown).enumerate().map(|(at, ((number_id, name), value))| {
        let selected = at == 1;
        let null = value == "NULL";
        let value_cell = slot(wide)
            .when(cells.code, |c| c.font_family(theme.mono_font_family.clone()))
            .when(selected && cells.changed, |c| c.bg(theme.warning.opacity(0.16)))
            .when(selected, |c| c.child(div().absolute().inset_0().bg(theme.tokens.table_active).border_1().border_color(theme.table_active_border)))
            .child(div().relative().flex_1().min_w_0().truncate().when(null, |v| v.italic().text_color(theme.muted_foreground)).child(value))
            .when(selected && cells.cut, |c| c.child(div().relative().flex_none().child(IconButton::new(key(id, "whole"), AppIcon::Maximize, "Show whole value"))));
        h_flex()
            .w_full()
            .h(px(22.))
            .when(at % 2 == 1, |l| l.bg(theme.table_even))
            .child(number((at + 1).to_string().into()))
            .child(slot(4.).justify_end().font_family(theme.mono_font_family.clone()).child(number_id))
            .child(slot(7.5).child(name))
            .child(value_cell)
    });
    v_flex().size_full().overflow_hidden().text_size(rems(0.8)).child(header).children(rows).into_any_element()
}

/// A state: the grid, the panel under it, and the line under both.
fn state(id: &'static str, cells: &Cells, panel: Option<DockedPanel>, hint: &'static str, short: &'static str, narrow: bool, cx: &App) -> AnyElement {
    let (width, wide) = if narrow { (25., 11.) } else { (42., 28.) };
    let split = docked_split(key(id, "split"), grid(id, cells, wide, cx)).panel(panel);
    let line = BottomLine::new()
        .count(Some("3 rows".into()))
        .hint((!hint.is_empty()).then(|| hint.into()))
        .short_hint((!short.is_empty()).then(|| short.into()));
    v_flex()
        .id(id)
        .flex_none()
        .w(rems(width))
        .overflow_hidden()
        .border_1()
        .border_color(cx.theme().border)
        .child(div().w_full().h(rems(20.6)).child(split))
        .child(line)
        .into_any_element()
}

const TYPING: &str = "changed · ↵ new line · ⌘↵ keep · Esc drop";
const TYPING_SHORT: &str = "↵ line · ⌘↵ keep · Esc";
/// The panel's header while it is typed into.
const TYPING_KEYS: &str = "↵ new line · ⌘↵ keep · Esc drop";
const CLOSES: &str = "⇧↵ closes";

fn render(_: &mut Window, cx: &mut App) -> AnyElement {
    let cx: &App = cx;
    let reading = |id: &'static str, title: &'static str, cells: &Cells, panel: DockedPanel| (title, state(id, cells, Some(panel), "", "", false, cx));
    let lines = Cells { shown: ["gift", "Leave at the side door and ring twice. …", "NULL"], ..NOTES };
    let json = Cells { name: "details", shown: ["{}", r#"{"gift":true,"wrap":"blue","notes":["ri…"#, "NULL"], code: true, ..NOTES };
    let null = Cells { shown: ["gift", "NULL", "fragile"], cut: false, ..NOTES };
    let bytes = Cells { name: "photo", shown: ["NULL", "0x89504E470D0A1A0A0000000D4948445200…", "NULL"], code: true, ..NOTES };
    let unsent = Cells { name: "manual", shown: ["see page 2", "<not shown: CLOB of 20,971,520 charac…", "NULL"], ..NOTES };
    let lay_out = |id: &str, on: bool| IconButton::labelled(key(id, "lay-out"), AppIcon::Format, "Lay out").pressed(on).tooltip("Lay out the JSON to read it; the value stays as it is");

    let states: Vec<(&'static str, AnyElement)> = vec![
        ("Closed: a cut cell offers the rest", state("wv-closed", &NOTES, None, "⇧↵ whole value", "", false, cx)),
        reading(
            "wv-line",
            "One long line",
            &NOTES,
            panel("wv-line", "note", format!("text · {}", count(LINE))).hint(CLOSES).action(copy("wv-line")).child(WholeValue::new("wv-line-value", written("wv-line", &[LINE], false, cx))),
        ),
        reading(
            "wv-lines",
            "Several lines",
            &lines,
            panel("wv-lines", "note", format!("text · {}", count_lines(LINES)))
                .hint(CLOSES)
                .action(copy("wv-lines"))
                .child(WholeValue::new("wv-lines-value", written("wv-lines", LINES, false, cx))),
        ),
        reading(
            "wv-json",
            "JSON, as the server sent it",
            &json,
            panel("wv-json", "details", format!("json · {}", count(JSON)))
                .hint(CLOSES)
                .action(lay_out("wv-json", false))
                .action(copy("wv-json"))
                .child(WholeValue::new("wv-json-value", written("wv-json", &[JSON], false, cx)).code()),
        ),
        reading(
            "wv-laid-out",
            "JSON, laid out",
            &json,
            panel("wv-laid-out", "details", format!("json · {}", count(JSON)))
                .hint(CLOSES)
                .action(lay_out("wv-laid-out", true))
                .action(copy("wv-laid-out"))
                .child(WholeValue::new("wv-laid-out-value", scrolls(written("wv-laid-out", JSON_LAID_OUT, false, cx), cx)).code()),
        ),
        (
            "Typed into, changed",
            state(
                "wv-typing",
                &Cells { changed: true, cut: false, ..lines },
                Some(
                    panel("wv-typing", "note", format!("text · {}", count_lines(EDITED)))
                        .hint(TYPING_KEYS)
                        .action(copy("wv-typing"))
                        .child(WholeValue::new("wv-typing-value", written("wv-typing", EDITED, true, cx)).typing().changed()),
                ),
                TYPING,
                TYPING_SHORT,
                false,
                cx,
            ),
        ),
        (
            "An agent's value, typed into",
            state(
                "wv-agent",
                &Cells { changed: true, cut: false, ..NOTES },
                Some(
                    panel("wv-agent", "note", format!("text · {}", count(LINE)))
                        .hint(TYPING_KEYS)
                        .action(copy("wv-agent"))
                        .child(WholeValue::new("wv-agent-value", written("wv-agent", &[LINE], true, cx)).typing().changed().agent()),
                ),
                "set by HelperBot · ↵ new line · ⌘↵ keep · Esc keeps its value",
                "set by HelperBot · Esc",
                false,
                cx,
            ),
        ),
        reading(
            "wv-read-only",
            "Read-only",
            &NOTES,
            panel("wv-read-only", "note", format!("text · {}", count(LINE)))
                .hint("Esc closes")
                .action(copy("wv-read-only"))
                .child(WholeValue::new("wv-read-only-value", written("wv-read-only", &[LINE], false, cx)).note("nfs-prod is read-only, so rows can’t be edited.")),
        ),
        (
            "NULL, typed into",
            state(
                "wv-null",
                &null,
                Some(
                    panel("wv-null", "note", "text · NULL").hint(TYPING_KEYS).action(copy("wv-null").disabled_because("nothing to copy")).child(
                        WholeValue::new(
                            "wv-null-value",
                            h_flex()
                                .items_center()
                                .child(div().w(px(1.)).h(rems(0.9)).bg(cx.theme().foreground))
                                .child(div().italic().text_color(cx.theme().muted_foreground).child("NULL")),
                        )
                        .typing()
                        .offer("NULL", |_, _, _| {}),
                    ),
                ),
                "NULL now; typing nothing keeps it · ⌘⇧N NULL · Esc undo",
                "NULL now · ⌘⇧N · Esc",
                false,
                cx,
            ),
        ),
        reading(
            "wv-bytes",
            "Binary",
            &bytes,
            panel("wv-bytes", "photo", "bytea · 2,048 bytes")
                .hint(CLOSES)
                .action(copy("wv-bytes"))
                .child(WholeValue::new("wv-bytes-value", scrolls(written("wv-bytes", &[BYTES], false, cx), cx)).code()),
        ),
        reading(
            "wv-unsent",
            "A value too large for a cell",
            &unsent,
            panel("wv-unsent", "manual", "CLOB · 20,971,520 characters").hint(CLOSES).action(copy("wv-unsent").disabled_because("the value isn’t here")).child(WholeValue::new(
                "wv-unsent-value",
                EmptyState::new("wv-unsent-why", AppIcon::Info, "This value isn’t here")
                    .description("It is more than a cell holds, so it can’t be read, copied or edited here. Exporting the query writes it whole; change it with SQL.")
                    .inline(),
            )),
        ),
        reading(
            "wv-long",
            "A very long value",
            &NOTES,
            panel("wv-long", "note", "text · 1,048,576 characters").hint(CLOSES).action(copy("wv-long")).child(
                WholeValue::new("wv-long-value", scrolls(written("wv-long", &[LINE], false, cx), cx))
                    .note("The first 262,144 characters. Copy takes the whole value.")
                    .offer("Show all", |_, _, _| {}),
            ),
        ),
        (
            "Narrow",
            state(
                "wv-narrow",
                &Cells { shown: ["gift", "Leave at the s…", "NULL"], changed: true, cut: false, ..NOTES },
                Some(
                    panel("wv-narrow", "note", format!("text · {}", count(LINE)))
                        .hint(TYPING_KEYS)
                        .action(copy("wv-narrow"))
                        .child(WholeValue::new("wv-narrow-value", scrolls(written("wv-narrow", &[LINE], false, cx), cx)).typing().changed()),
                ),
                TYPING,
                TYPING_SHORT,
                true,
                cx,
            ),
        ),
    ];
    let heading = ["wv-h-0", "wv-h-1", "wv-h-2", "wv-h-3", "wv-h-4", "wv-h-5", "wv-h-6", "wv-h-7", "wv-h-8", "wv-h-9", "wv-h-10", "wv-h-11", "wv-h-12"];
    let (mut left, mut right) = (v_flex().flex_none().gap(rems(1.)), v_flex().flex_none().gap(rems(1.)));
    for (n, ((title, drawn), id)) in states.into_iter().zip(heading).enumerate() {
        let drawn = part(id, title, drawn);
        if n % 2 == 0 {
            left = left.child(drawn);
        } else {
            right = right.child(drawn);
        }
    }
    h_flex()
        .id(WHOLE_VALUE.root)
        .w_full()
        .items_start()
        .bg(cx.theme().background)
        .px(rems(1.))
        .py(rems(0.8))
        .gap(rems(1.6))
        .child(left)
        .child(right)
        .test_support()
        .into_any_element()
}
