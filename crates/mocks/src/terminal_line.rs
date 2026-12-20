//! Phase 25: one block of the Terminal tab with its status on the first
//! line. The left margin (who, when, how long, the state with its word) is
//! gone; the block's first line carries all of it, packed right as in the
//! Agent panel's rows: the who mark (the person, or the agent's bot) before
//! the query's name, then at the right edge the time it finished, the time
//! taken and the outcome as an icon whose word opens on hover. The statement
//! and the result below it use the full width. Sizes are the terminal's own
//! (`tab/view.rs`: title Inter 13 semibold, query mono 14/22 with a faint ❯,
//! result mono 13/20 on the title bar's surface).
//!
//! Not here: the prompt line, the commit bar and the transaction's rail
//! (their own boards), and how the block is chosen or run (the tab's).

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, FontWeight, HighlightStyle, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Role, SharedString, StatefulInteractiveElement as _, Styled as _, StyledText, Window, div, rems};
use jnana_ui::system::{MarkKind, StateMark, YouMark};
use jnana_ui::{Accent, AgentMark, AppIcon, IconButton, tabular_figures};

use crate::{Board, EntryPoint};

const OPENS: &[EntryPoint] = &[
    EntryPoint { place: "a Terminal tab (⌘T, then a statement)", opens: "one block per input, newest at the bottom", new: false },
    EntryPoint { place: "the Agent panel (a step's arrival)", opens: "the same block, lit in the agent tint", new: false },
];

pub const LINE: Board = Board {
    id: "terminal-line",
    phase: "25",
    title: "Terminal tab: one block, status on its first line",
    note: "Three invisible lines hold the whole block: (1) the icon line at the left: the who mark, the statement's ❯ and the result surface's left edge; (2) the text line: the query's name, the statement and the result's text all start on it; (3) the right edge: the time, the time taken and the outcome icon end on it, and so does the result surface. \
           Two blocks of the Terminal tab, yours and an agent's. The left margin is gone: its who, time, duration and state move onto the block's first line, the way the Agent panel's rows carry them. First line, left to right: the who mark (the person for your statements, the agent's bot for an agent's; no name written, the icon's label and hover say who), the query's name in semibold with the agent's reason after it, muted; then packed against the right edge: the time it finished (muted), the time taken (the run-time blue), and the outcome as an icon alone (Committed, Read), its word on hover. Below, the statement (mono, the SQL colours, a faint ❯) and the result on the title bar's surface use the full width, so a wide result gains the margin's 132 px. \
           Changed from today: no margin column; no state word drawn (it was always shown; now on hover, as in the Agent panel); no ◷ before the time taken; the agent's name is not written on every block (the bot mark is its mark; its name is the mark's label). Not drawn: the selected block's bar (Open in grid, ⋯), the result's copy button on hover, the transaction rail in the gutter, the commit bar, and the other states (running, failed, refused, not run). \
           Decisions for approval: (1) the time finished stays on the first line, as asked (the Agent panel dropped it); (2) the narrow layout (under 90 columns), which today folds the margin into one meta line above the block, no longer needs that line.",
    entry_points: OPENS,
    size: (760., 560.),
    root: "terminal-line",
    render: line,
};

pub const NARROW: Board = Board {
    id: "terminal-line-narrow",
    phase: "25",
    title: "Terminal tab: the same blocks in a narrow tab",
    note: "The two blocks of terminal-line in a 430 px tab (today's under-90-columns case, which folds the margin into one meta line above the block). Nothing folds any more: the first line keeps its order, the right edge (time, time taken, outcome icon) never shrinks, and the name gives way first, ending in an ellipsis, then the agent's reason (the agent's block shows the reason cut off entirely at this width). The statement wraps under its ❯ as it does today; the result is clipped at the edge here (the live one scrolls sideways, as today). \
           Decision for approval: at this width the time finished could also drop, leaving the time taken and the icon; it is kept here because it takes only 3.5 rem.",
    entry_points: OPENS,
    size: (430., 560.),
    root: "terminal-line-narrow",
    render: narrow,
};

/// The editor's line-number colour is fainter than muted text; this is the
/// nearest token for the board.
fn rule(cx: &App) -> Hsla {
    cx.theme().highlight_theme.style.editor_line_number.unwrap_or(cx.theme().muted_foreground)
}

fn syntax(cx: &App, name: &str, fallback: Hsla) -> Hsla {
    cx.theme().highlight_theme.style(name).and_then(|s| s.color).unwrap_or(fallback)
}

/// Highlight spans for each token's first occurrence in `text`, in text
/// order and never overlapping, so every range is inside the text by
/// construction. A token not in the text draws nothing.
fn spans(text: &str, tokens: &[(&str, HighlightStyle)]) -> Vec<(std::ops::Range<usize>, HighlightStyle)> {
    let mut from = 0;
    let mut out = Vec::new();
    for (token, style) in tokens {
        if let Some(at) = text[from..].find(token) {
            let start = from + at;
            out.push((start..start + token.len(), *style));
            from = start + token.len();
        }
    }
    out
}

/// One component's face: a family and a size. UI text sizes are in rem; code
/// sizes are a multiple of the theme's mono size.
#[derive(Clone)]
pub(crate) struct Face {
    pub family: SharedString,
    pub size: f32,
}

/// The fonts of a block's parts. `today` is what the Terminal tab uses.
#[derive(Clone)]
pub(crate) struct Faces {
    pub name: Face,
    pub reason: Face,
    pub time: Face,
    pub query: Face,
    pub result: Face,
}

impl Faces {
    /// The chosen set (option B of `terminal-fonts`, approved 20 Dec 2026):
    /// Inter for the name and reason, JetBrains Mono for the times, the
    /// statement and the result.
    pub(crate) fn chosen(_: &App) -> Self {
        let face = |family: &'static str, size: f32| Face { family: SharedString::from(family), size };
        Self { name: face("Inter", 0.875), reason: face("Inter", 0.8125), time: face("JetBrains Mono", 0.6875), query: face("JetBrains Mono", 14. / 13.), result: face("JetBrains Mono", 12.5 / 13.) }
    }

    /// What the tab used before the choice (option A).
    pub(crate) fn today(cx: &App) -> Self {
        let ui = cx.theme().font_family.clone();
        let mono = cx.theme().mono_font_family.clone();
        let face = |family: &SharedString, size: f32| Face { family: family.clone(), size };
        Self { name: face(&ui, 0.8667), reason: face(&ui, 0.8667), time: face(&ui, 0.75), query: face(&mono, 14. / 13.), result: face(&mono, 1.) }
    }
}

/// Who ran a block.
#[derive(Clone, Copy)]
enum By {
    You,
    Agent,
}

/// One block's fixed content.
struct Block {
    /// Unique id prefix.
    id: &'static str,
    by: By,
    name: &'static str,
    /// The agent's reason, after the name.
    reason: Option<&'static str>,
    finished: &'static str,
    took: &'static str,
    outcome: (MarkKind, &'static str),
    sql: &'static [&'static str],
    /// The result's lines (text only; the colours are found in it).
    result: &'static [&'static str],
}

const MINE: Block = Block {
    id: "tl-you",
    by: By::You,
    name: "Close small refunds",
    reason: None,
    finished: "18:40:12",
    took: "3.4 s",
    outcome: (MarkKind::Committed, "Committed"),
    sql: &["UPDATE refunds SET status = 'closed'", "WHERE opened_on < '2026-01-01' AND amount < 20", "RETURNING id, status, amount;"],
    result: &[" id   | status | amount", "------+--------+--------", " 1042 | closed |   12.50", " 1043 | closed |    8.00", " 1051 | closed |   19.99", "(3 rows)"],
};

const THEIRS: Block = Block {
    id: "tl-agent",
    by: By::Agent,
    name: "Count open refunds",
    reason: Some("to check what is left before closing"),
    finished: "18:41:02",
    took: "4 ms",
    outcome: (MarkKind::Read, "Read"),
    sql: &["SELECT count(*) AS open_refunds", "FROM refunds WHERE status = 'open';"],
    result: &[" open_refunds", "--------------", "           17", "(1 row)"],
};

/// The first line: who, name and reason, then packed right the time it
/// finished, the time taken and the outcome icon.
fn first_line(b: &Block, f: &Faces, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let who = match b.by {
        By::You => YouMark::new(format!("{}-who", b.id)).small().into_any_element(),
        By::Agent => AgentMark::new(format!("{}-who", b.id), "PanelBot").small().into_any_element(),
    };
    let word: &'static str = b.outcome.1;
    h_flex()
        .id(SharedString::from(format!("{}-title", b.id)))
        .test_support()
        .role(Role::Label)
        .aria_label(b.name)
        .w_full()
        .min_w_0()
        .items_center()
        .gap_1()
        .line_height(rems(1.3333))
        .child(div().flex_none().w(rems(1.)).flex().justify_center().child(who))
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .gap(rems(0.8))
                .whitespace_nowrap()
                .child(div().flex_none().max_w_full().truncate().font_family(f.name.family.clone()).text_size(rems(f.name.size)).text_color(theme.foreground).font_weight(FontWeight::SEMIBOLD).child(b.name))
                .children(b.reason.map(|r| div().min_w_0().truncate().font_family(f.reason.family.clone()).text_size(rems(f.reason.size)).text_color(theme.muted_foreground).child(r))),
        )
        .child(
            div()
                .id(SharedString::from(format!("{}-at", b.id)))
                .test_support()
                .role(Role::Label)
                .aria_label(format!("finished at {}", b.finished))
                .flex_none()
                .font_family(f.time.family.clone())
                .text_size(rems(f.time.size))
                .font_features(tabular_figures())
                .text_color(theme.muted_foreground)
                .child(b.finished),
        )
        .child(
            div()
                .id(SharedString::from(format!("{}-ms", b.id)))
                .test_support()
                .role(Role::Label)
                .aria_label(format!("took {}", b.took))
                .flex_none()
                .font_family(f.time.family.clone())
                .text_size(rems(f.time.size))
                .font_features(tabular_figures())
                .text_color(Accent::RunTime.color(cx))
                .child(b.took),
        )
        .child(
            div()
                .id(SharedString::from(format!("{}-outcome", b.id)))
                .test_support()
                .role(Role::Image)
                .aria_label(word)
                .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(word).build(window, cx))
                .flex_none()
                .child(StateMark::new(b.outcome.0).tight()),
        )
        .into_any_element()
}

fn query(b: &Block, f: &Faces, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let size = theme.mono_font_size * f.query.size;
    let height = size * (22. / 14.);
    let keyword = HighlightStyle { color: Some(syntax(cx, "keyword", theme.primary)), ..Default::default() };
    let string = HighlightStyle { color: Some(syntax(cx, "string", theme.success)), ..Default::default() };
    let number = HighlightStyle { color: Some(syntax(cx, "number", theme.warning)), ..Default::default() };
    let words = [("UPDATE", keyword), ("SET", keyword), ("WHERE", keyword), ("AND", keyword), ("RETURNING", keyword), ("SELECT", keyword), ("FROM", keyword), ("AS", keyword), ("'closed'", string), ("'2026-01-01'", string), ("'open'", string)];
    v_flex()
        .id(SharedString::from(format!("{}-query", b.id)))
        .test_support()
        .role(Role::Label)
        .aria_label(b.sql.join(" "))
        .w_full()
        .font_family(f.query.family.clone())
        .text_size(size)
        .line_height(height)
        .children(b.sql.iter().enumerate().map(|(i, text)| {
            // Each known word that the line holds, in the order it appears.
            let mut found: Vec<(usize, &str, HighlightStyle)> = words.iter().filter_map(|(w, s)| text.find(w).map(|at| (at, *w, *s))).collect();
            // A trailing number is the last such token, never one inside a string.
            if text.ends_with(" 20") {
                found.push((text.len() - 2, "20", number));
            }
            found.sort_by_key(|(at, ..)| *at);
            let tokens: Vec<(&str, HighlightStyle)> = found.into_iter().map(|(_, w, s)| (w, s)).collect();
            h_flex()
                .w_full()
                .items_start()
                .text_color(theme.foreground)
                .gap_1()
                // The ❯ stands in the same 1 rem column, centred, as the who
                // mark of the first line, so the two share one vertical line.
                .child(div().flex_none().w(rems(1.)).flex().justify_center().whitespace_nowrap().text_color(rule(cx)).child(if i == 0 { "❯" } else { "" }))
                .child(div().flex_1().min_w_0().child(StyledText::new(text.to_string()).with_highlights(spans(text, &tokens))))
        }))
        .into_any_element()
}

fn result(b: &Block, f: &Faces, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let faint = HighlightStyle { color: Some(rule(cx)), ..Default::default() };
    let head = HighlightStyle { color: Some(theme.foreground), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() };
    let number = HighlightStyle { color: Some(syntax(cx, "number", theme.warning)), ..Default::default() };
    let string = HighlightStyle { color: Some(syntax(cx, "string", theme.success)), ..Default::default() };
    let line_h = theme.mono_font_size * f.result.size * (20. / 13.);
    let lines: Vec<(String, Vec<(std::ops::Range<usize>, HighlightStyle)>)> = b
        .result
        .iter()
        .enumerate()
        .map(|(i, text)| {
            let spans = match i {
                0 => vec![(0..text.len(), head)],
                1 => vec![(0..text.len(), faint)],
                _ if text.starts_with('(') => Vec::new(),
                _ => {
                    // Numbers and the closed status by what the cell holds.
                    let mut out = Vec::new();
                    let mut at = 0;
                    for cell in text.split('|') {
                        let trimmed = cell.trim();
                        let start = at + cell.find(trimmed).unwrap_or(0);
                        if !trimmed.is_empty() {
                            let style = if trimmed.chars().all(|c| c.is_ascii_digit() || c == '.') { number } else { string };
                            out.push((start..start + trimmed.len(), style));
                        }
                        at += cell.len() + 1;
                    }
                    out
                }
            };
            (text.to_string(), spans)
        })
        .collect();
    v_flex()
        .id(SharedString::from(format!("{}-result", b.id)))
        .test_support()
        .role(Role::Label)
        .aria_label(format!("Result, {}", b.result.last().copied().unwrap_or_default().trim_matches(['(', ')'])))
        .w_full()
        .mt(rems(0.4))
        .rounded(rems(0.4))
        .border_1()
        .border_color(theme.border)
        .bg(theme.title_bar)
        .overflow_hidden()
        .child(
            v_flex()
                .items_start()
                // The result's text starts on the text line (the name's and
                // the statement's): 1 rem column + 0.25 rem gap, less the
                // surface's 1 px border.
                .pl(rems(1.1833))
                .pr_3()
                .py(rems(0.4))
                .font_family(f.result.family.clone())
                .text_size(theme.mono_font_size * f.result.size)
                .line_height(line_h)
                .text_color(theme.foreground)
                .whitespace_nowrap()
                .children(lines.into_iter().map(|(text, spans)| StyledText::new(text).with_highlights(spans))),
        )
        .into_any_element()
}

fn block(b: &Block, f: &Faces, cx: &App) -> AnyElement {
    let theme = cx.theme();
    v_flex()
        .id(SharedString::from(b.id))
        .test_support()
        .w_full()
        .px_4()
        .pt(rems(0.6667))
        .pb_3()
        .gap(rems(0.2667))
        .border_t_1()
        .border_color(theme.border)
        .child(first_line(b, f, cx))
        .child(query(b, f, cx))
        .child(result(b, f, cx))
        .into_any_element()
}

/// The board's one switch: draws the three invisible lines over the blocks
/// (off at first), so the alignment can be checked by eye. The lines are the
/// board's own aid, not part of the screen it specifies.
fn guided(root: &'static str, blocks: Vec<AnyElement>, window: &mut Window, cx: &mut App) -> AnyElement {
    let on = window.use_keyed_state(SharedString::from(format!("{root}-guides")), cx, |_, _| false);
    let shown = *on.read(cx);
    let theme = cx.theme();
    let guide = |id: &'static str, label: &'static str| div().id(SharedString::from(format!("{root}-guide-{id}"))).test_support().role(Role::Image).aria_label(label).absolute().top_0().bottom_0().w(gpui_kit::px(1.)).bg(theme.danger.opacity(0.55));
    let toggle = IconButton::in_bar(format!("{root}-guides-toggle"), AppIcon::Format, if shown { "Hide alignment lines" } else { "Show alignment lines" })
        .pressed(shown)
        .on_click({
            let on = on.clone();
            move |_, _, cx| on.update(cx, |v, cx| {
                *v = !*v;
                cx.notify();
            })
        });
    v_flex()
        .id(root)
        .w_full()
        .child(h_flex().w_full().justify_end().px_4().py_1().child(toggle))
        .child(
            div()
                .relative()
                .w_full()
                .child(v_flex().w_full().children(blocks))
                // Icon line: the centre of the 1 rem icon column (block padding 1 rem).
                .children(shown.then(|| guide("icons", "Icon line").left(rems(1.5))))
                // Text line: 1 rem padding + 1 rem column + 0.25 rem gap.
                .children(shown.then(|| guide("text", "Text line").left(rems(2.25))))
                // Right edge: the block's 1 rem right padding.
                .children(shown.then(|| guide("edge", "Right edge").right(rems(1.)))),
        )
        .test_support()
        .into_any_element()
}

/// Your block's first line and statement only (the result is the caller's),
/// in the chosen fonts: the head of the result-grid board.
pub(crate) fn head_and_statement(id: &'static str, cx: &App) -> (AnyElement, AnyElement) {
    let f = Faces::chosen(cx);
    let b = Block { id, ..MINE };
    (first_line(&b, &f, cx), query(&b, &f, cx))
}

/// The agent's block of the board, drawn in the given fonts (used by the
/// font-options board).
pub(crate) fn agent_block(id: &'static str, f: &Faces, cx: &App) -> AnyElement {
    block(&Block { id, ..THEIRS }, f, cx)
}

fn narrow(window: &mut Window, cx: &mut App) -> AnyElement {
    // Ids carry their own prefix, so both boards can be open in one session.
    const MINE_N: Block = Block { id: "tln-you", name: "Close small refunds from before the new year", ..MINE };
    const THEIRS_N: Block = Block { id: "tln-agent", ..THEIRS };
    let f = Faces::chosen(cx);
    guided(NARROW.root, vec![block(&MINE_N, &f, cx), block(&THEIRS_N, &f, cx)], window, cx)
}

fn line(window: &mut Window, cx: &mut App) -> AnyElement {
    let f = Faces::chosen(cx);
    guided(LINE.root, vec![block(&MINE, &f, cx), block(&THEIRS, &f, cx)], window, cx)
}
