//! Drawing the prompt's suggestions (phase 13c, boards Terminal, Scene
//! "terminal", HintEdges), by 13b's approach (a): Jnana draws the grey text
//! itself, laid out right after the caret from the prompt editor's
//! `range_to_bounds(cursor..cursor)` in the same frame, with the keys at
//! their stops; the list opens upward above the prompt, mirrored (row 0,
//! the grey text's, at the bottom next to the prompt), in register with
//! the typed text. A chosen whole query strikes through the statement it
//! would replace, and the grey line is only Tab "replaces". Never the kit's inline completion, and never Enter in a
//! hint (Enter runs at the prompt).

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::h_flex;
use gpui_kit::component::input::EditorState;
use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, Context, ContentMask, Entity, IntoElement, ParentElement as _, Pixels, SharedString,
    Styled as _, Window, canvas, deferred, div, point, relative, rems,
};
use jnana_ui::{HintLabel, Keycap, QueryRow, SuggestKey, SuggestionFooter, SuggestionList, SuggestionRow, SuggestionRule, ghost_colors};

use super::TerminalTab;
use crate::suggest::{Grey, HintKey, RowKind, rest_of_word};

/// The list's widest (820 px on the board), in rems of the 15 px base.
const LIST_MAX_W: f32 = 54.6667;
/// The list's gap above the prompt line (2 px on the board).
const LIST_GAP: f32 = 0.1333;
/// What the list's footer names (board Scene "terminal").
const FOOTER: &str = "⌃R searches all your history";

impl TerminalTab {
    /// The grey text after the caret, over the prompt's editor.
    pub(super) fn render_ghost(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let model = self.suggestions();
        // A chosen whole query adds nothing after the caret: only its key.
        let grey = model.grey().or_else(|| model.replaces().map(|_| Grey { text: String::new(), first_word: 0..0, strong: false }))?;
        // Only for the text it was made for (a frame may come between a
        // keystroke and the model catching up).
        let (text, caret) = model.typed_text();
        let editor = self.editor.read(cx);
        if text != editor.text().to_string() || caret != editor.cursor() {
            return None;
        }
        let colors = ghost_colors(cx);
        let theme = cx.theme();
        let hints = model.hints();
        // The pieces in order: text runs and the keys at their stops.
        let build = |with_end: bool| -> AnyElement {
            let mut line = h_flex()
                .flex_none()
                .items_center()
                .font_family(theme.mono_font_family.clone())
                .text_size(theme.mono_font_size)
                .whitespace_nowrap();
            let mut from = 0;
            let strong = model.is_strong();
            let run = |line: gpui_kit::Div, text: &str, start: usize| -> gpui_kit::Div {
                if text.is_empty() {
                    return line;
                }
                // A strong line's first word is a step darker.
                let split = if strong { grey.first_word.end.clamp(start, start + text.len()) - start } else { 0 };
                let (dark, light) = text.split_at(split);
                line.when_not_empty(dark, |l| l.child(div().text_color(colors.first).child(SharedString::from(dark.to_string()))))
                    .when_not_empty(light, |l| l.child(div().text_color(colors.rest).child(SharedString::from(light.to_string()))))
            };
            for h in &hints {
                if h.key == HintKey::TakeAll && !with_end {
                    continue;
                }
                let at = h.at.min(grey.text.len());
                line = run(line, &grey.text[from..at], from);
                from = at;
                let key = match h.key {
                    HintKey::Tab => SuggestKey::Tab,
                    HintKey::TakeAll => SuggestKey::TakeAll,
                };
                line = line.child(Keycap::new(key).shortened(h.shortened));
                if let Some(label) = h.label {
                    line = line.child(HintLabel::new(label));
                }
            }
            line = run(line, &grey.text[from..], from);
            line.into_any_element()
        };
        let full = build(true);
        // A long line: the end keycap goes, only Tab stays at its stop.
        let short = hints.iter().any(|h| h.key == HintKey::TakeAll).then(|| build(false));
        let editor = self.editor.clone();
        Some(
            canvas(
                move |bounds, window, cx| place_at_caret(&editor, full, short, bounds, window, cx),
                |bounds, ghost, window, cx| {
                    window.with_content_mask(Some(ContentMask { bounds }), |window| {
                        if let Some(mut ghost) = ghost {
                            ghost.paint(window, cx);
                        }
                    });
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .into_any_element(),
        )
    }

    /// The list, opening upward above the prompt, mirrored so the first row
    /// ↑ reaches is the grey text's: the lead group nearest the prompt (row
    /// 0 at the bottom), the rule, the other group above it; the footer
    /// next to the prompt. Rows sit in register with the typed text (their
    /// SQL starts where it starts).
    pub(super) fn render_suggestion_list(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let model = self.suggestions();
        let rows = model.rows();
        if rows.is_empty() {
            return None;
        }
        let (text, caret) = model.typed_text();
        let chosen = model.chosen();
        let split = model.split();
        let tab = cx.weak_entity();
        let place: SharedString = self.connection_name(cx).into();
        let mut list = SuggestionList::new();
        for (i, row) in rows.iter().enumerate().rev() {
            // Drawn top down from the last row: the rule sits between the
            // other group (above) and the lead group (below).
            if split == Some(i + 1) {
                list = list.child(SuggestionRule);
            }
            let id = ("terminal-suggestion", i);
            let pick = {
                let tab = tab.clone();
                move |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut App| {
                    _ = tab.update(cx, |t, cx| t.pick_suggestion(i, window, cx));
                }
            };
            let selected = chosen == Some(i);
            let element = match &row.kind {
                RowKind::Word { kind } => {
                    let typed = text.get(row.replace.start..caret).unwrap_or("");
                    let (typed, inserted) = match rest_of_word(typed, &row.text) {
                        Some(rest) => (typed.to_string(), rest),
                        None => (String::new(), row.text.clone()),
                    };
                    SuggestionRow::word(id, typed, inserted, kind.clone()).selected(selected).on_click(pick).into_any_element()
                }
                RowKind::Continuation { typed, time } => SuggestionRow::continuation(id, typed.clone(), row.label.clone())
                    .place(Some(place.clone()))
                    .time(time.clone().map(SharedString::from))
                    .selected(selected)
                    .on_click(pick)
                    .into_any_element(),
                RowKind::Query { name, time, .. } => QueryRow::new(id, row.text.clone())
                    .name(name.clone().map(SharedString::from))
                    .time(time.clone().map(SharedString::from))
                    .place(Some(place.clone()))
                    .engine(Some(self.engine))
                    .suggestion()
                    .selected(selected)
                    .on_click(pick)
                    .into_any_element(),
            };
            list = list.child(element);
        }
        let footer = SuggestionFooter::new(FOOTER);
        let footer = if chosen.is_some() { footer.key(SuggestKey::Tab.label(), if model.replaces().is_some() { "Replace" } else { "Insert" }).key(SuggestKey::Esc.label(), "Hide") } else { footer.keys(SuggestionFooter::TERMINAL) };
        let list = list.footer(footer);
        Some(
            deferred(
                div()
                    .absolute()
                    .left(rems(-jnana_ui::SUGGESTION_ROW_INSET.0))
                    .bottom(relative(1.))
                    .mb(rems(LIST_GAP))
                    .w(relative(1.))
                    .max_w(rems(LIST_MAX_W))
                    .child(list),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    /// A click on row `i`: it goes in, as Tab does with it chosen.
    fn pick_suggestion(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.suggest.model.choose(i);
        self.suggest_key(crate::suggest::Key::Tab, window, cx);
        self.focus_prompt(window, cx);
    }
}

/// `when` for a non-empty text run.
trait WhenNotEmpty: Sized {
    fn when_not_empty(self, text: &str, f: impl FnOnce(Self) -> Self) -> Self;
}

impl WhenNotEmpty for gpui_kit::Div {
    fn when_not_empty(self, text: &str, f: impl FnOnce(Self) -> Self) -> Self {
        if text.is_empty() { self } else { f(self) }
    }
}

/// Lays the grey line out right after the caret, centred on its line; the
/// short form (no end keycap) when the full one would run past the edge.
fn place_at_caret(
    editor: &Entity<EditorState>,
    mut full: AnyElement,
    short: Option<AnyElement>,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> Option<AnyElement> {
    let caret = {
        let state = editor.read(cx);
        let at = state.cursor();
        state.range_to_bounds(&(at..at))?
    };
    if caret.bottom() < bounds.top() || caret.top() > bounds.bottom() {
        return None;
    }
    window.with_content_mask(Some(ContentMask { bounds }), |window| {
        let size = full.layout_as_root(AvailableSpace::min_size(), window, cx);
        let x = caret.origin.x + caret.size.width;
        let (mut ghost, size) = match short {
            Some(mut short) if x + size.width > bounds.right() => {
                let size = short.layout_as_root(AvailableSpace::min_size(), window, cx);
                (short, size)
            }
            _ => (full, size),
        };
        let at = point(x, caret.origin.y + (caret.size.height - size.height) / 2.);
        ghost.prepaint_at(at, window, cx);
        Some(ghost)
    })
}
