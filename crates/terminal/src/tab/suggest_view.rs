//! Drawing the prompt's suggestions (phase 13c, boards Terminal, Scene
//! "terminal", HintEdges), by 13b's approach (a): Jnana draws the grey text
//! itself, laid out right after the caret from the prompt editor's
//! `range_to_bounds(cursor..cursor)` in the same frame, with the keys at
//! their stops; the list opens upward above the prompt, mirrored (row 0,
//! the grey text's, at the bottom next to the prompt) when it fits, else
//! below it top down; in register with
//! the typed text. A chosen whole query strikes through the statement it
//! would replace, and the grey line is only Tab "replaces". Never the kit's inline completion, and never Enter in a
//! hint (Enter runs at the prompt).

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::h_flex;
use gpui_kit::component::input::EditorState;
use gpui_kit::{
    AnyElement, App, AvailableSpace, Bounds, Context, ContentMask, Entity, IntoElement, ParentElement as _, Pixels, SharedString,
    Size, Styled as _, Window, canvas, deferred, div, point, rems,
};
use jnana_ui::{GhostKey, HintLabel, QueryRow, SuggestKey, SuggestionFooter, SuggestionList, SuggestionRow, SuggestionRule, ghost_colors};

use super::TerminalTab;
use crate::suggest::{FooterKeys, Grey, HintKey, RowKind, rest_of_word};

/// The list's widest (820 px on the board), in rems of the 15 px base.
const LIST_MAX_W: f32 = 54.6667;
/// The list's gap above the prompt line (2 px on the board).
const LIST_GAP: f32 = 0.1333;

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
                // The prompt's type (phase 18: the query's mono 14).
                .text_size(super::view::query_type(theme).0)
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
                line.when_not_empty(dark, |l| l.child(div().text_color(colors.first()).child(SharedString::from(dark.to_string()))))
                    .when_not_empty(light, |l| l.child(div().text_color(colors.rest()).child(SharedString::from(light.to_string()))))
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
                line = line.child(GhostKey::new(key).shortened(h.shortened));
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

    /// The list: upward above the prompt when it fits between the prompt
    /// and the top of the transcript, mirrored so the first row ↑ reaches
    /// is the grey text's (row 0 at the bottom, the rule, the other group
    /// above it; the footer next to the prompt). Otherwise below the prompt
    /// in the normal top-down order, row 0 first, with ↓ Choose. Never over
    /// the tab bar or the status line: cut to the space there is. Rows sit
    /// in register with the typed text (their SQL starts where it starts).
    pub(super) fn render_suggestion_list(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let model = self.suggestions();
        if model.rows().is_empty() {
            return None;
        }
        // Not for a caret that moved since (no key may take it, either).
        let editor = self.editor.read(cx);
        if !model.is_for(&editor.text().to_string(), editor.cursor()) {
            return None;
        }
        let up = self.build_list(false, cx);
        let down = self.build_list(true, cx);
        let scroll = self.scroll.clone();
        let below = self.suggest.below.clone();
        let placed = std::rc::Rc::new(std::cell::Cell::new(None::<Bounds<Pixels>>));
        let mask = placed.clone();
        Some(
            deferred(
                canvas(
                    move |prompt, window, cx| {
                        let rem = window.rem_size();
                        let area = scroll.bounds();
                        let gap = rems(LIST_GAP).to_pixels(rem);
                        let left = prompt.left() - rems(jnana_ui::SUGGESTION_ROW_INSET.0).to_pixels(rem);
                        let width = (prompt.right() - left).min(rems(LIST_MAX_W).to_pixels(rem));
                        let space = Size { width: AvailableSpace::Definite(width), height: AvailableSpace::MinContent };
                        let above = prompt.top() - gap - area.top();
                        let under = area.bottom() - prompt.bottom() - gap;
                        let (mut up, mut down) = (up, down);
                        let height = up.layout_as_root(space, window, cx).height;
                        let go_below = height > above && (height <= under || under > above);
                        below.set(go_below);
                        let (mut list, height) = if go_below { let h = down.layout_as_root(space, window, cx).height; (down, h) } else { (up, height) };
                        // Cut to the room there is (the end away from the prompt goes).
                        let (origin, room) = if go_below {
                            (point(left, prompt.bottom() + gap), Bounds::from_corners(point(left, prompt.bottom() + gap), point(left + width, area.bottom())))
                        } else {
                            (point(left, prompt.top() - gap - height), Bounds::from_corners(point(left, area.top()), point(left + width, prompt.top() - gap)))
                        };
                        mask.set(Some(room));
                        window.with_content_mask(Some(ContentMask { bounds: room }), |window| list.prepaint_at(origin, window, cx));
                        list
                    },
                    move |_, mut list, window, cx| {
                        let room = placed.get();
                        window.with_content_mask(room.map(|bounds| ContentMask { bounds }), |window| list.paint(window, cx));
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    /// The list's element for one direction: `below`, rows top down from
    /// row 0; else mirrored, row 0 at the bottom next to the prompt.
    fn build_list(&self, below: bool, cx: &Context<Self>) -> AnyElement {
        let model = self.suggestions();
        let rows = model.rows();
        let (text, caret) = model.typed_text();
        let chosen = model.chosen();
        let split = model.split();
        let tab = cx.weak_entity();
        let place: SharedString = self.connection_name(cx).into();
        let order: Vec<usize> = if below { (0..rows.len()).collect() } else { (0..rows.len()).rev().collect() };
        let mut list = SuggestionList::new();
        for i in order {
            let row = &rows[i];
            // The rule between the groups: before the other group's first
            // row going down, after it going up.
            if (below && split == Some(i)) || (!below && split == Some(i + 1)) {
                list = list.child(SuggestionRule);
            }
            // From what the row is, not where it sits: a re-ranked list never
            // hands one row's element state to another.
            let tag = match &row.kind {
                RowKind::Word { .. } => "word",
                RowKind::Continuation { .. } => "line",
                RowKind::Query { .. } => "query",
            };
            let id = gpui_kit::ElementId::Name(format!("terminal-suggestion-{tag}-{}-{}", row.replace.start, row.text).into());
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
        let footer = SuggestionFooter::new(super::suggest_ui::footer_source(cfg!(target_os = "macos")));
        let footer = match model.footer_keys(below) {
            FooterKeys::Replace => footer.key(SuggestKey::Tab.label(), "Replace").key(SuggestKey::Esc.label(), "Hide"),
            FooterKeys::Insert => footer.key(SuggestKey::Tab.label(), "Insert").key(SuggestKey::Esc.label(), "Hide"),
            FooterKeys::TerminalBelow => footer.keys(SuggestionFooter::TERMINAL_BELOW),
            FooterKeys::ChooseUp => footer.keys(SuggestionFooter::CHOOSE_UP),
            FooterKeys::ChooseDown => footer.keys(SuggestionFooter::CHOOSE_DOWN),
            FooterKeys::Terminal => footer.keys(SuggestionFooter::TERMINAL),
        };
        div().w_full().child(list.footer(footer)).into_any_element()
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
