//! Board `editor-tools`: Format SQL, Wrap long lines and Find in SQL inside the
//! editor, at its top right, while the keyboard is in it (the user: "they
//! should appear only when you are editing inside the editor, otherwise they
//! should fade away").
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. The three stand on the editor's own ground.
//! - Type: none.
//! - Layout: one line of code high, clear of the scrollbar; the note a run
//!   leaves stands left of them.
//! - One idea: the text wins. Where the line being typed reaches them, they
//!   are gone.
//!
//! Reviewed against the defaults it could fall into: a framed floating toolbar
//! is one more box over the text; a strip kept free for them costs every query
//! a line; showing them only under the pointer hides them from who types.
//!
//! Not here: the tools and their fade (`jnana_ui::system::EditorTools`), the
//! note's words (the query crate's), the find bar (the kit's); the editor and
//! the path row are drawn here.

use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, StyledText, TestSupportExt as _, Window, div,
    prelude::FluentBuilder as _, px, rems,
};
use jnana_ui::AppIcon;
use jnana_ui::sql_hl::{Styles, highlights, slice};
use jnana_ui::system::{EditorTools, IconButton, sql_type};

use crate::connection_form::part;
use crate::{Board, EntryPoint};

pub const EDITOR_TOOLS: Board = Board {
    id: "editor-tools",
    phase: "42",
    title: "The editor's tools, in its corner while you type",
    note: "With the keyboard in the editor the three are there; without it they fade away. Where the line being typed reaches them they are gone too; the pointer in the corner brings them back. The path row keeps where the query runs, Explain and Run.",
    entry_points: &[
        EntryPoint { place: "the editor's top right, while the keyboard is in it", opens: "Format SQL, Wrap long lines (pressed while on), Find in SQL; a click leaves the keyboard in the editor. Moved from the path row", new: true },
        EntryPoint { place: "the pointer in that corner, while a long line being typed hides them", opens: "the three again, until the next key", new: true },
        EntryPoint { place: "⌘⇧F; the palette and the Edit menu: Format SQL", opens: "unchanged", new: false },
        EntryPoint { place: "the palette: Toggle word wrap; the View menu: Toggle Word Wrap", opens: "unchanged", new: false },
        EntryPoint { place: "⌘F in the editor; the Edit menu: Find in SQL…", opens: "the find bar; the three are gone while it is open. Esc closes it", new: false },
        EntryPoint { place: "the note after a run that named a query", opens: "unchanged: left of the three, gone after 6 s", new: false },
    ],
    size: (1320., 1260.),
    root: "editor-tools",
    render,
};

const SHORT: &[&str] = &["SELECT id, status, total", "FROM public.orders", "WHERE status = 'held'", "ORDER BY placed_at DESC;"];
const NAMED: &[&str] = &["-- jnana: Held orders", "SELECT id, status, total", "FROM public.orders", "WHERE status = 'held';"];
const LONG: &[&str] = &["SELECT id, status, total, placed_at, shipping_region_code, fulfilment_channel, customer_reference_note FROM public.orders", "WHERE status = 'held'", "ORDER BY placed_at DESC;"];
/// A place in the long line that the frame shows, where the three would stand.
const UNDER_THE_CORNER: usize = 70;

/// The caret at the end of a line.
fn end(lines: &[&str], line: usize) -> Option<(usize, usize)> {
    Some((line, lines[line].len()))
}

fn key(id: &str, what: &str) -> SharedString {
    format!("{id}-{what}").into()
}

/// The path row without the three: where the query runs, and the run commands.
fn path(id: &'static str, cx: &App) -> AnyElement {
    let theme = cx.theme();
    h_flex()
        .flex_none()
        .w_full()
        .h(jnana_ui::BAR_HEIGHT)
        .pl_3()
        .pr_1p5()
        .gap_1()
        .items_center()
        .border_b_1()
        .border_color(theme.border)
        .text_sm()
        .text_color(theme.muted_foreground)
        .child(div().flex_1().min_w_0().truncate().child(Label::new("Shop / shop / public").id(key(id, "path"))))
        .child(IconButton::labelled(key(id, "explain"), AppIcon::Explain, "Explain"))
        .child(IconButton::in_bar(key(id, "run"), AppIcon::Run, "Run").primary())
        .child(IconButton::in_bar(key(id, "run-file"), AppIcon::RunScript, "Run file").primary_on(jnana_ui::Accent::TabQuery))
        .into_any_element()
}

/// The lines of a statement in SQL's colours. Coloured as one text, as the
/// editor does: a line on its own ("FROM public.orders") is no statement, and
/// its keywords stay plain.
pub(crate) fn sql_lines(lines: &[&'static str], cx: &App) -> Vec<(&'static str, Styles)> {
    let colours = highlights(&lines.join("\n"), cx.theme());
    let mut start = 0;
    lines
        .iter()
        .map(|line| {
            let styles = slice(&colours.full_styles, start..start + line.len());
            start += line.len() + 1;
            (*line, styles)
        })
        .collect()
}

/// The code, with the caret in a line, before its `at`th byte.
pub(crate) fn code(id: &'static str, lines: &[&'static str], caret: Option<(usize, usize)>, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let (size, line_height) = sql_type(cx);
    let drawn = sql_lines(lines, cx).into_iter().enumerate().map(|(n, (line, styles))| {
        let at = caret.filter(|(row, _)| *row == n).map(|(_, at)| at);
        let (before, after) = line.split_at(at.unwrap_or(line.len()));
        let piece = |text: &'static str, from: usize| StyledText::new(text).with_highlights(slice(&styles, from..from + text.len()));
        h_flex()
            .gap_3()
            .whitespace_nowrap()
            .child(div().w(rems(1.5)).flex_none().text_right().text_color(theme.muted_foreground).child((n + 1).to_string()))
            .child(
                h_flex()
                    .flex_none()
                    .child(piece(before, 0))
                    .when(at.is_some(), |line| line.child(div().flex_none().w(px(1.)).h(rems(0.95)).bg(theme.foreground)))
                    .when(!after.is_empty(), |line| line.child(piece(after, before.len()))),
            )
    });
    v_flex()
        .id(key(id, "code"))
        .size_full()
        .overflow_hidden()
        .pt(px(2.))
        .font_family(theme.mono_font_family.clone())
        .text_size(size)
        .line_height(line_height)
        .text_color(theme.foreground)
        .children(drawn)
        .into_any_element()
}

fn tools(id: &'static str, here: bool, wrap: bool) -> EditorTools {
    EditorTools::new(key(id, "corner"), here)
        .tool(IconButton::new(key(id, "format"), AppIcon::Format, "Format SQL"))
        .tool(IconButton::new(key(id, "wrap"), AppIcon::WordWrap, "Word wrap").pressed(wrap).tooltip(if wrap { "Stop wrapping long lines" } else { "Wrap long lines" }).named("Word wrap"))
        .tool(IconButton::new(key(id, "find"), AppIcon::Find, "Find in SQL"))
}

/// What a run said of the name it gave.
fn note(id: &'static str, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let act = |words: &'static str| div().flex_none().text_color(theme.link).child(words);
    h_flex()
        .id(key(id, "note"))
        .pl_2p5()
        .pr_2()
        .h(rems(22. / 15.))
        .gap_1p5()
        .items_center()
        .text_size(rems(0.75))
        .bg(theme.popover)
        .text_color(theme.popover_foreground)
        .border_1()
        .border_color(theme.border)
        .rounded(theme.radius)
        .shadow_md()
        .child(act("✦"))
        .child("Named it “Held orders”")
        .child(act("Rename"))
        .child(act("Undo ⌘Z"))
        .into_any_element()
}

/// The kit's find bar, over the whole editor's width.
fn find_bar(id: &'static str, cx: &App) -> AnyElement {
    let theme = cx.theme();
    h_flex()
        .flex_none()
        .w_full()
        .py_2()
        .px_3()
        .gap_2()
        .items_center()
        .bg(theme.popover)
        .border_b_1()
        .border_color(theme.border)
        .text_sm()
        .child(h_flex().flex_1().h(rems(1.6)).px_2().items_center().border_1().border_color(theme.ring).rounded(theme.radius).child("held"))
        .child(div().text_color(theme.muted_foreground).child("1/1"))
        .child(IconButton::new(key(id, "previous"), AppIcon::Up, "Previous match"))
        .child(IconButton::new(key(id, "next"), AppIcon::Expanded, "Next match"))
        .child(IconButton::new(key(id, "close-find"), AppIcon::Close, "Close"))
        .into_any_element()
}

/// One editor under its path row, `width` rem wide.
fn editor(id: &'static str, width: f32, over: Option<AnyElement>, code: AnyElement, corner: Option<EditorTools>, under: Option<AnyElement>, cx: &App) -> AnyElement {
    let theme = cx.theme();
    v_flex()
        .id(id)
        .flex_none()
        .w(rems(width))
        .overflow_hidden()
        .border_1()
        .border_color(theme.border)
        .bg(theme.background)
        .child(path(id, cx))
        .children(over)
        .child(div().relative().w_full().h(rems(9.)).child(code).children(corner))
        .children(under)
        .into_any_element()
}

fn render(_: &mut Window, cx: &mut App) -> AnyElement {
    let cx: &App = cx;
    const WIDE: f32 = 41.;
    let typing = editor("et-typing", WIDE, None, code("et-typing", SHORT, end(SHORT, 2), cx), Some(tools("et-typing", true, false)), None, cx);
    let gone = editor("et-gone", WIDE, None, code("et-gone", SHORT, None, cx), Some(tools("et-gone", false, false)), None, cx);
    let noted = editor("et-note", WIDE, None, code("et-note", NAMED, end(NAMED, 3), cx), Some(tools("et-note", true, false).note(Some(note("et-note", cx)))), None, cx);
    let noted_gone = editor("et-note-gone", WIDE, None, code("et-note-gone", NAMED, None, cx), Some(tools("et-note-gone", false, false).note(Some(note("et-note-gone", cx)))), None, cx);
    let over = editor("et-long", WIDE, None, code("et-long", LONG, end(LONG, 1), cx), Some(tools("et-long", true, false)), None, cx);
    let under = editor("et-long-typed", WIDE, None, code("et-long-typed", LONG, Some((0, UNDER_THE_CORNER)), cx), Some(tools("et-long-typed", true, false).reached(Some(UNDER_THE_CORNER))), None, cx);
    let find = editor("et-find", WIDE, Some(find_bar("et-find", cx)), code("et-find", SHORT, None, cx), None, None, cx);
    let row = h_flex().w_full().px_2().py_1().border_t_1().border_color(cx.theme().border).child(note("et-narrow", cx)).into_any_element();
    let narrow = editor("et-narrow", 24., None, code("et-narrow", NAMED, end(NAMED, 3), cx), Some(tools("et-narrow", true, false)), Some(row), cx);
    let column = || v_flex().flex_none().gap(rems(1.));
    h_flex()
        .id(EDITOR_TOOLS.root)
        .w_full()
        .items_start()
        .bg(cx.theme().background)
        .px(rems(1.))
        .py(rems(0.8))
        .gap(rems(1.6))
        .child(
            column()
                .child(part("et-h-typing", "Typing", typing))
                .child(part("et-h-note", "With the note after a run", noted))
                .child(part("et-h-long", "A long line, the caret on another", over))
                .child(part("et-h-find", "Find open", find)),
        )
        .child(
            column()
                .child(part("et-h-gone", "The keyboard elsewhere", gone))
                .child(part("et-h-note-gone", "The note, the keyboard elsewhere", noted_gone))
                .child(part("et-h-long-typed", "The caret on the long line", under))
                .child(part("et-h-narrow", "A narrow editor: the note under the code, as today", narrow)),
        )
        .test_support()
        .into_any_element()
}
