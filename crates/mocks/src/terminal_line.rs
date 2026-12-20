//! Phase 25: one block of the Terminal tab, as it is drawn today (before any
//! improvement): the margin (who, when and how long, the state with its
//! word), then the body (the query's name, the statement, the result in its
//! surface). Drawn from the terminal's own measurements (`tab/view.rs`:
//! margin 132 px of Inter 12, title Inter 13 semibold, query mono 14/22
//! with a faint ❯, result mono 13/20 on the title bar's surface), so the
//! improvements can be drawn against it.
//!
//! Not here: the prompt line, the commit bar and the transaction's rail
//! (their own boards), and how the block is chosen or run (the tab's).

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, FontWeight, HighlightStyle, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, StatefulInteractiveElement as _, Styled as _, StyledText, Window, div, rems};
use jnana_ui::system::{MarkKind, StateMark, YouMark};
use jnana_ui::{Accent, tabular_figures};

use crate::{Board, EntryPoint};

const OPENS: &[EntryPoint] = &[
    EntryPoint { place: "a Terminal tab (⌘T, then a statement)", opens: "one block per input, newest at the bottom", new: false },
    EntryPoint { place: "the Agent panel (a step's arrival)", opens: "the same block, lit in the agent tint", new: false },
];

pub const LINE: Board = Board {
    id: "terminal-line",
    phase: "25",
    title: "Terminal tab: one block, as it is today",
    note: "One regular block of the Terminal tab, as it is drawn now, to improve from. Left, the margin: who ran it (You, with the person mark), when it finished and how long it took (clock, ◷ and the time you waited), then its state with the word, always shown (here Committed). Right, the body: the query's name (Inter 13 semibold, with the agent's reason after it when an agent ran it), the statement (mono 14/22 in the SQL colours, a faint ❯ before it), and the result on the title bar's surface with a hairline and radius 6 (mono 13/20, the table, then the row count). \
           Nothing here is new: this is the existing view, recorded so the improvements can be drawn against it. Not drawn: the selected block's bar (Open in grid, ⋯), the result's copy button on hover, the transaction rail in the gutter, the commit bar under the transaction's last block.",
    entry_points: OPENS,
    size: (760., 270.),
    root: "terminal-line",
    render: line,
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

/// One margin line: Inter 12, 18 high.
fn margin_line(cx: &App) -> gpui_kit::Div {
    let theme = cx.theme();
    h_flex().h(rems(1.2)).gap(rems(0.4)).items_center().whitespace_nowrap().overflow_hidden().font_family(theme.font_family.clone()).text_size(rems(0.8))
}

fn margin(cx: &App) -> AnyElement {
    let theme = cx.theme();
    v_flex()
        .id("terminal-line-margin")
        .test_support()
        .flex_none()
        .w(rems(8.8))
        .pt(rems(0.0667))
        .text_color(theme.muted_foreground)
        .child(margin_line(cx).child(YouMark::new("terminal-line-you")).child(div().flex_none().text_color(theme.foreground).font_weight(FontWeight::MEDIUM).child("You")))
        .child(
            margin_line(cx)
                .id("terminal-line-time")
                .test_support()
                .aria_label("18:40:12, 3.4 s")
                .child(div().flex_none().child("18:40:12"))
                .child(
                    h_flex()
                        .flex_none()
                        .gap(rems(0.2667))
                        .text_color(Accent::RunTime.color(cx))
                        .font_features(tabular_figures())
                        .child(div().flex_none().child("◷"))
                        .child(div().flex_none().child("3.4 s")),
                ),
        )
        .child(
            margin_line(cx)
                .id("terminal-line-state")
                .test_support()
                .aria_label("Committed · 3.4 s")
                .child(StateMark::new(MarkKind::Committed).with_word("Committed", theme.success)),
        )
        .into_any_element()
}

fn query(cx: &App) -> AnyElement {
    let theme = cx.theme();
    let size = theme.mono_font_size * (14. / 13.);
    let height = size * (22. / 14.);
    let keyword = HighlightStyle { color: Some(syntax(cx, "keyword", theme.primary)), ..Default::default() };
    let string = HighlightStyle { color: Some(syntax(cx, "string", theme.success)), ..Default::default() };
    let number = HighlightStyle { color: Some(syntax(cx, "number", theme.warning)), ..Default::default() };
    // (text, highlights as byte ranges), one entry per line of the statement.
    // Found in the text, never counted by hand: a miscount is an
    // out-of-range panic in GPUI's StyledText.
    let sql: [(&str, Vec<(std::ops::Range<usize>, HighlightStyle)>); 3] = [
        ("UPDATE refunds SET status = 'closed'", spans("UPDATE refunds SET status = 'closed'", &[("UPDATE", keyword), ("SET", keyword), ("'closed'", string)])),
        ("WHERE opened_on < '2026-01-01' AND amount < 20", spans("WHERE opened_on < '2026-01-01' AND amount < 20", &[("WHERE", keyword), ("'2026-01-01'", string), ("AND", keyword), (" 20", number)])),
        ("RETURNING id, status, amount;", spans("RETURNING id, status, amount;", &[("RETURNING", keyword)])),
    ];
    v_flex()
        .id("terminal-line-query")
        .test_support()
        .w_full()
        .font_family(theme.mono_font_family.clone())
        .text_size(size)
        .line_height(height)
        .children(sql.into_iter().enumerate().map(|(i, (text, highlights))| {
            h_flex()
                .w_full()
                .items_start()
                .text_color(theme.foreground)
                .child(div().flex_none().whitespace_nowrap().text_color(rule(cx)).child(if i == 0 { "❯ " } else { "  " }))
                .child(div().flex_1().min_w_0().child(StyledText::new(text.to_string()).with_highlights(highlights)))
        }))
        .into_any_element()
}

fn result(cx: &App) -> AnyElement {
    let theme = cx.theme();
    let faint = HighlightStyle { color: Some(rule(cx)), ..Default::default() };
    let head = HighlightStyle { color: Some(theme.foreground), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() };
    let number = HighlightStyle { color: Some(syntax(cx, "number", theme.warning)), ..Default::default() };
    let string = HighlightStyle { color: Some(syntax(cx, "string", theme.success)), ..Default::default() };
    let line_h = theme.mono_font_size * (20. / 13.);
    // (text, spans) per result line: the header, a rule, three rows, the count.
    let row = |text: &str, id: &str, amount: &str| (text.to_string(), spans(text, &[(id, number), ("closed", string), (amount, number)]));
    let rows: Vec<(String, Vec<(std::ops::Range<usize>, HighlightStyle)>)> = vec![
        (" id   | status | amount".to_string(), spans(" id   | status | amount", &[("id", head), ("status", head), ("amount", head)])),
        ("------+--------+--------".to_string(), spans("------+--------+--------", &[("------+--------+--------", faint)])),
        row(" 1042 | closed |   12.50", "1042", "12.50"),
        row(" 1043 | closed |    8.00", "1043", "8.00"),
        row(" 1051 | closed |   19.99", "1051", "19.99"),
        ("(3 rows)".to_string(), Vec::new()),
    ];
    v_flex()
        .id("terminal-line-result")
        .test_support()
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
                .children(rows.into_iter().map(|(text, spans)| StyledText::new(text).with_highlights(spans))),
        )
        .into_any_element()
}

fn line(_: &mut Window, cx: &mut App) -> AnyElement {
    let theme = cx.theme();
    let title = h_flex()
        .id("terminal-line-title")
        .test_support()
        .aria_label("Close small refunds")
        .w_full()
        .font_family(theme.font_family.clone())
        .text_size(rems(0.8667))
        .line_height(rems(1.3333))
        .child(div().flex_none().text_color(theme.foreground).font_weight(FontWeight::SEMIBOLD).child("Close small refunds"));
    h_flex()
        .id(LINE.root)
        .w_full()
        .items_start()
        .gap_3()
        .px_4()
        .pt(rems(0.6667))
        .pb_3()
        .border_t_1()
        .border_color(theme.border)
        .child(margin(cx))
        .child(v_flex().flex_1().min_w_0().child(title).child(query(cx)).child(result(cx)))
        .test_support()
        .into_any_element()
}
