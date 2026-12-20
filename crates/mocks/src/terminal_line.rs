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
use jnana_ui::{Accent, AgentMark, tabular_figures};

use crate::{Board, EntryPoint};

const OPENS: &[EntryPoint] = &[
    EntryPoint { place: "a Terminal tab (⌘T, then a statement)", opens: "one block per input, newest at the bottom", new: false },
    EntryPoint { place: "the Agent panel (a step's arrival)", opens: "the same block, lit in the agent tint", new: false },
];

pub const LINE: Board = Board {
    id: "terminal-line",
    phase: "25",
    title: "Terminal tab: one block, status on its first line",
    note: "Two blocks of the Terminal tab, yours and an agent's. The left margin is gone: its who, time, duration and state move onto the block's first line, the way the Agent panel's rows carry them. First line, left to right: the who mark (the person for your statements, the agent's bot for an agent's; no name written, the icon's label and hover say who), the query's name in semibold with the agent's reason after it, muted; then packed against the right edge: the time it finished (muted), the time taken (the run-time blue), and the outcome as an icon alone (Committed, Read), its word on hover. Below, the statement (mono, the SQL colours, a faint ❯) and the result on the title bar's surface use the full width, so a wide result gains the margin's 132 px. \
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
fn first_line(b: &Block, cx: &App) -> AnyElement {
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
        .font_family(theme.font_family.clone())
        .text_size(rems(0.8667))
        .line_height(rems(1.3333))
        .child(div().flex_none().w(rems(1.)).flex().justify_center().child(who))
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .gap(rems(0.8))
                .whitespace_nowrap()
                .child(div().flex_none().max_w_full().truncate().text_color(theme.foreground).font_weight(FontWeight::SEMIBOLD).child(b.name))
                .children(b.reason.map(|r| div().min_w_0().truncate().text_color(theme.muted_foreground).child(r))),
        )
        .child(
            div()
                .id(SharedString::from(format!("{}-at", b.id)))
                .test_support()
                .role(Role::Label)
                .aria_label(format!("finished at {}", b.finished))
                .flex_none()
                .text_xs()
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
                .text_xs()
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

fn query(b: &Block, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let size = theme.mono_font_size * (14. / 13.);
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
        .font_family(theme.mono_font_family.clone())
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
                .child(div().flex_none().whitespace_nowrap().text_color(rule(cx)).child(if i == 0 { "❯ " } else { "  " }))
                .child(div().flex_1().min_w_0().child(StyledText::new(text.to_string()).with_highlights(spans(text, &tokens))))
        }))
        .into_any_element()
}

fn result(b: &Block, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let faint = HighlightStyle { color: Some(rule(cx)), ..Default::default() };
    let head = HighlightStyle { color: Some(theme.foreground), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() };
    let number = HighlightStyle { color: Some(syntax(cx, "number", theme.warning)), ..Default::default() };
    let string = HighlightStyle { color: Some(syntax(cx, "string", theme.success)), ..Default::default() };
    let line_h = theme.mono_font_size * (20. / 13.);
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
                .px_3()
                .py(rems(0.4))
                .font_family(theme.mono_font_family.clone())
                .text_size(theme.mono_font_size)
                .line_height(line_h)
                .text_color(theme.foreground)
                .whitespace_nowrap()
                .children(lines.into_iter().map(|(text, spans)| StyledText::new(text).with_highlights(spans))),
        )
        .into_any_element()
}

fn block(b: &Block, cx: &App) -> AnyElement {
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
        .child(first_line(b, cx))
        .child(query(b, cx))
        .child(result(b, cx))
        .into_any_element()
}

fn narrow(_: &mut Window, cx: &mut App) -> AnyElement {
    // Ids carry their own prefix, so both boards can be open in one session.
    const MINE_N: Block = Block { id: "tln-you", name: "Close small refunds from before the new year", ..MINE };
    const THEIRS_N: Block = Block { id: "tln-agent", ..THEIRS };
    v_flex().id(NARROW.root).w_full().child(block(&MINE_N, cx)).child(block(&THEIRS_N, cx)).test_support().into_any_element()
}

fn line(_: &mut Window, cx: &mut App) -> AnyElement {
    v_flex().id(LINE.root).w_full().child(block(&MINE, cx)).child(block(&THEIRS, cx)).test_support().into_any_element()
}
