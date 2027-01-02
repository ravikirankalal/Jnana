//! Suggestions in the editor (phase 13b): the grey text after the caret
//! with its key hints, the two-group list under the line, and the keys.
//! The model is [`crate::suggest`]; this feeds it and draws it.
//!
//! - **Drawing (spike option (a)):** the grey text and its keycaps are laid
//!   out by the tab right after the caret, over the editor, after the
//!   editor's own layout of the same frame (as the gutter badges are), so
//!   they follow scrolling without lag. The kit's inline completion is not
//!   used: it draws one colour and takes everything on Tab.
//! - **Only at a line's end:** text after the caret on the same line would
//!   sit under the grey text; there the grey text does not show (the list
//!   still does).
//! - **Keys:** the editor's own key actions (`IndentInline` for Tab,
//!   `MoveRight`, `MoveEnd` for ⌘→, `MoveToNextWord` for Ctrl+→, `Enter`,
//!   `Escape`, `MoveUp`, `MoveDown`) are caught on the tab before the editor
//!   sees them, and pass through when nothing is suggested.
//! - **Sources:** Words from [`crate::complete::SqlCompletions`] (often used
//!   tables first), History's continuations and recent queries of this
//!   connection, read off the UI thread after a pause in typing.
//! - **IME:** nothing is suggested while a composition is under way.

use std::ops::Range;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::component::input::{CompletionProvider as _, TextDecoration, TextDecorationCollection};
use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::{
    AnchoredPositionMode, AnyElement, App, AvailableSpace, Bounds, ContentMask, Context, Entity, EntityInputHandler as _, Focusable as _,
    HighlightStyle, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, SharedString, StrikethroughStyle, Styled as _, Task, Window, anchored,
    canvas, deferred, div, point, px, rems,
};
use gpui_kit::component::input::EditorState;
use jnana_db::{HintKey, HintUses};
use jnana_ui::{AppPrefs, GhostKey, HintLabel, QueryRow, SuggestKey, SuggestionFooter, SuggestionList, SuggestionRow, SuggestionRule};
use lsp_types::{CompletionContext, CompletionResponse, CompletionTriggerKind};

use super::QueryTab;
use crate::complete::SqlCompletions;
use crate::suggest::{Cont, Effect, Found, Key, Recent, Row, Suggest, Switches, Took, Word, at_line_end, kind_word};

/// The pause after typing before suggestions are fetched afresh.
const PAUSE: Duration = Duration::from_millis(120);
/// The list's width (640 px on the 15 px base).
const LIST_WIDTH_REMS: f32 = 42.6667;
/// The widest the list grows for long lines.
const LIST_MAX_REMS: f32 = 72.;
/// A row's insets and its where and when columns with their gaps.
const ROW_SIDE_REMS: f32 = 16.8;

/// The tab's suggestion state.
pub(crate) struct EditorSuggest {
    pub(crate) model: Suggest,
    /// The fetch waiting for a pause (dropping it cancels it).
    pending: Option<Task<()>>,
    /// How often Tab and take-all took grey text; read on first use.
    uses: Option<HintUses>,
    /// Words: the editor's completions, asked directly (the kit's own
    /// completion menu is not used).
    words: Rc<SqlCompletions>,
    /// The statement a chosen whole query would replace, struck through.
    strike: TextDecorationCollection,
    /// The editor's text after the last edit, to tell typing at the caret
    /// from edits made elsewhere (a name comment added on run, a format).
    last_text: String,
    /// The connection the model was built for: another one's history or
    /// names never show (a tab moved to a new connection drops them).
    connection: Option<uuid::Uuid>,
}

impl EditorSuggest {
    pub(crate) fn new(words: Rc<SqlCompletions>, strike: TextDecorationCollection) -> Self {
        Self { model: Suggest::none(), pending: None, uses: None, words, strike, last_text: String::new(), connection: None }
    }
}

/// A grey line's pieces, in order after the caret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum GhostPart {
    /// What Tab takes: one step darker.
    First(String),
    /// The rest of the suggestion.
    Rest(String),
    /// A keycap at the stop its key leaves the caret at.
    Key(SuggestKey, bool),
    /// A quiet word after the keycaps ("insert", "replaces").
    Label(&'static str),
}

/// The grey line for the model: the grey text, or the chosen row.
/// `hints`: Preferences › Editor › Show keys next to suggestions.
pub(crate) fn ghost_parts(model: &Suggest, hints: bool, uses: HintUses, terminal: bool) -> Vec<GhostPart> {
    let tab = GhostPart::Key(SuggestKey::Tab, uses.shortened(HintKey::Tab));
    let all = GhostPart::Key(SuggestKey::TakeAll, uses.shortened(HintKey::TakeAll));
    let mut parts = Vec::new();
    match (model.chosen_row(), model.grey()) {
        (Some(Row::Query { .. }), _) => {
            if hints && !terminal {
                parts.push(GhostPart::Key(SuggestKey::Enter, false));
                parts.push(GhostPart::Label("replaces"));
            }
        }
        (Some(row), _) => {
            if let Some(added) = row.added() {
                parts.push(GhostPart::Rest(added.to_string()));
            }
            if hints {
                parts.push(GhostPart::Key(SuggestKey::Tab, false));
                if !terminal {
                    parts.push(GhostPart::Key(SuggestKey::Enter, false));
                }
                parts.push(GhostPart::Label("insert"));
            }
        }
        (None, Some(grey)) => {
            parts.push(GhostPart::First(grey.first().to_string()));
            if hints {
                parts.push(tab);
            }
            if !grey.rest().is_empty() {
                parts.push(GhostPart::Rest(grey.rest().to_string()));
                if hints {
                    parts.push(all);
                }
            }
        }
        (None, None) => {}
    }
    parts
}

/// When a query last ran: "07:12" today, "Yesterday", "Mon" this week, else
/// "3 Dec".
pub(crate) fn when(at: chrono::DateTime<chrono::Utc>, now: chrono::DateTime<chrono::Local>) -> String {
    let at = at.with_timezone(&chrono::Local);
    let days = (now.date_naive() - at.date_naive()).num_days();
    match days {
        0 => at.format("%H:%M").to_string(),
        1 => "Yesterday".into(),
        2..=6 => at.format("%a").to_string(),
        _ => at.format("%-d %b").to_string(),
    }
}

/// Char indices into `text` as byte ranges, one per run of adjacent hits.
fn char_hits(text: &str, hits: &[usize]) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    for (ci, (bi, ch)) in text.char_indices().enumerate() {
        if hits.contains(&ci) {
            match out.last_mut() {
                Some(last) if last.end == bi => last.end = bi + ch.len_utf8(),
                _ => out.push(bi..bi + ch.len_utf8()),
            }
        }
    }
    out
}

/// A row's element id from what it is, not where it ranks: a refresh that
/// reorders the list keeps each row's identity.
fn row_id(row: &Row) -> usize {
    use std::hash::{Hash as _, Hasher as _};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    match row {
        Row::Word { insert, kind, .. } => ("word", insert, kind).hash(&mut h),
        Row::Cont { insert, .. } => ("cont", insert).hash(&mut h),
        Row::Query { sql, .. } => ("query", sql).hash(&mut h),
    }
    h.finish() as usize
}

/// Where the line holding `caret` starts.
fn line_start(text: &str, caret: usize) -> usize {
    text[..caret].rfind('\n').map_or(0, |i| i + 1)
}


impl QueryTab {
    /// The suggestions, as they stand (for tests and automation).
    pub fn suggestions(&self) -> &Suggest {
        &self.suggest.model
    }

    /// Shows suggestions built from `found` for the editor's text and caret
    /// now, as a fetch would (tests: no database or history needed).
    #[cfg(any(test, feature = "test-support"))]
    pub fn show_suggestions_for_test(&mut self, prefix: &str, found: Found, cx: &mut Context<Self>) {
        let (text, caret) = {
            let editor = self.editor.read(cx);
            (editor.value().to_string(), editor.cursor())
        };
        self.suggest.pending = None;
        self.suggest.connection = self.connection(cx);
        self.suggest.model = Suggest::build(&text, caret, prefix, found, Switches::default());
        self.sync_strike(cx);
        cx.notify();
    }

    /// Whether the model is for the editor's text and caret now.
    fn suggest_current(&self, cx: &App) -> bool {
        let editor = self.editor.read(cx);
        let model = &self.suggest.model;
        !model.is_empty()
            && model.caret() == editor.cursor()
            && model.text() == editor.value().as_ref()
            // A selection would be replaced by the suggestion's edit.
            && editor.selected_range().is_empty()
            && self.suggest.connection == self.connection(cx)
    }

    /// A composition (IME) is under way in the editor.
    pub(super) fn composing(&self, window: &mut Window, cx: &mut App) -> bool {
        self.editor.update(cx, |editor, cx| editor.marked_text_range(window, cx)).is_some()
    }

    pub(super) fn hint_uses(&mut self, cx: &App) -> HintUses {
        *self.suggest.uses.get_or_insert_with(|| AppPrefs::global(cx).store().map(|s| s.hint_uses()).unwrap_or_default())
    }

    /// One more use of a grey-text key: kept here at once, written to the
    /// store off the UI thread.
    fn bump_hint_use(&mut self, key: HintKey, cx: &mut Context<Self>) {
        let mut uses = self.hint_uses(cx);
        match key {
            HintKey::Tab => uses.tab = uses.tab.saturating_add(1),
            HintKey::TakeAll => uses.take_all = uses.take_all.saturating_add(1),
        }
        self.suggest.uses = Some(uses);
        if let Some(store) = AppPrefs::global(cx).store().cloned() {
            cx.background_executor().spawn(async move {
                if let Err(e) = store.bump_hint_use(key) {
                    log::warn!("query: could not count a suggestion key: {e}");
                }
            })
            .detach();
        }
    }

    /// History was cleared (Preferences › History › Clear history…): when
    /// the clear took this tab's connection, the shown rows (History's
    /// continuations and queries among them) go, a fetch reading the old
    /// history is dropped, and the often used tables and columns are read
    /// afresh.
    pub(super) fn on_history_cleared(&mut self, cx: &mut Context<Self>) {
        let cleared = jnana_ui::HistoryCleared::global(cx);
        let ours = cleared.generation > 0
            && (cleared.connection.is_none() || self.connection(cx).is_some_and(|c| cleared.covers(c)));
        if ours {
            self.suggest.words.forget_history();
            self.clear_suggestions(cx);
        }
    }

    /// Hides the suggestions (and drops a fetch on its way).
    pub(super) fn clear_suggestions(&mut self, cx: &mut Context<Self>) {
        self.suggest.pending = None;
        if !self.suggest.model.is_empty() {
            self.suggest.model = Suggest::none();
            self.sync_strike(cx);
            cx.notify();
        }
    }

    /// After the user typed in the editor: typing that fits keeps the
    /// suggestions; then fresh ones are fetched after a pause.
    pub(super) fn suggest_after_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (text, caret) = {
            let editor = self.editor.read(cx);
            (editor.value().to_string(), editor.cursor())
        };
        // Nothing seen yet (a tab's first edit): taken as typing.
        let typing = self.suggest.last_text.is_empty() || typed_at_caret(&self.suggest.last_text, &text, caret);
        self.suggest.last_text = text.clone();
        // An edit away from the caret (the name comment a run adds, a
        // format) is not typing: it closes the suggestions, fetches none.
        if !typing {
            self.clear_suggestions(cx);
            return;
        }
        if !self.suggest.model.typed(&text, caret) {
            self.sync_strike(cx);
        }
        cx.notify();
        if !self.editor.focus_handle(cx).is_focused(window) {
            return;
        }
        self.suggest.pending = Some(cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            _ = this.update_in(cx, |t, window, cx| t.fetch_suggestions(false, window, cx));
        }));
    }

    /// Fetches suggestions for the caret now. `invoked`: Ctrl+Space asked,
    /// so even an empty word gets the list.
    pub(super) fn fetch_suggestions(&mut self, invoked: bool, window: &mut Window, cx: &mut Context<Self>) {
        let prefs = AppPrefs::global(cx).suggestions();
        let on = Switches { grey: prefs.grey, words: prefs.words, history: prefs.history };
        if !(on.grey || on.words || on.history) || self.composing(window, cx) {
            self.clear_suggestions(cx);
            return;
        }
        let (text, caret, selection) = {
            let editor = self.editor.read(cx);
            (editor.value().to_string(), editor.cursor(), editor.selected_range())
        };
        if !selection.is_empty() {
            self.clear_suggestions(cx);
            return;
        }
        let engine = self.engine(cx);
        // Names known now (the schema snapshot, the columns fetched so far)
        // tell a whole name typed from one still being typed.
        let snapshot = self.connection(cx).and_then(|id| jnana_connections::SchemaCatalog::global(cx).read(cx).snapshot(id));
        let columns = self.suggest.words.columns();
        let complete_name = |t: &str, c: usize| {
            crate::complete::completes_name(t, c, engine, snapshot.as_ref().map(|s| &s.objects[..]), &columns.borrow())
        };
        let Some(plan) = crate::suggest::plan_with(&text, caret, engine, invoked, &complete_name) else {
            self.clear_suggestions(cx);
            return;
        };
        let statement = plan.statement.clone();
        let typed = plan.typed.clone();
        let want_words = on.words && plan.want_words;
        // Asked from the task: the provider reads this tab, which is being
        // updated here.
        let words = want_words.then(|| {
            let rope = if plan.space { gpui_kit::component::input::Rope::from(plan.words_text.as_str()) } else { self.editor.read(cx).text().clone() };
            (self.suggest.words.clone(), rope)
        });
        let (words_offset, space, sure) = (plan.words_offset, plan.space, plan.sure);
        let history = (on.history && !typed.trim().is_empty())
            .then(|| jnana_connections::StatementLog::global(cx).read(cx).history())
            .flatten();
        let (connection, engine) = (self.connection(cx), engine.unwrap_or(jnana_db::Engine::DEFAULT));
        let history = cx.background_executor().spawn(async move {
            let (Some(h), Some(connection)) = (history, connection) else { return (Vec::new(), Vec::new()) };
            let conts = h.continuations(connection, &typed, engine, 8).unwrap_or_else(|e| {
                log::warn!("query: history continuations: {e}");
                Vec::new()
            });
            let recent = h.recent_matching(connection, &typed, 8).unwrap_or_else(|e| {
                log::warn!("query: recent queries: {e}");
                Vec::new()
            });
            (conts, recent)
        });
        let start = plan.start;
        let prefix = plan.prefix.clone();
        self.suggest.pending = Some(cx.spawn_in(window, async move |this, cx| {
            let words = words.and_then(|(provider, rope)| {
                let context = CompletionContext { trigger_kind: CompletionTriggerKind::INVOKED, trigger_character: None };
                cx.update(|window, cx| provider.completions(&rope, words_offset, context, window, cx)).ok()
            });
            let items = match words {
                Some(task) => match task.await {
                    Ok(CompletionResponse::Array(items)) => items,
                    Ok(CompletionResponse::List(list)) => list.items,
                    Err(_) => Vec::new(),
                },
                None => Vec::new(),
            };
            let (conts, recent) = history.await;
            _ = this.update_in(cx, |t, window, cx| {
                // Only for the text and caret it was asked for.
                {
                    let editor = t.editor.read(cx);
                    if editor.cursor() != caret || editor.value().as_ref() != text || !editor.selected_range().is_empty() {
                        return;
                    }
                }
                // Fetched for another connection than the tab's now.
                if t.connection(cx) != connection {
                    return;
                }
                {
                }
                if t.composing(window, cx) {
                    return;
                }
                let now = chrono::Local::now();
                let found = Found {
                    words: items
                        .into_iter()
                        .map(|i| {
                            let insert = match &i.text_edit {
                                Some(lsp_types::CompletionTextEdit::Edit(e)) => e.new_text.clone(),
                                _ => i.label.clone(),
                            };
                            let insert = if space { format!(" {insert}") } else { insert };
                            Word { insert, kind: kind_word(i.kind, i.detail.as_deref()), start }
                        })
                        .collect(),
                    continuations: conts
                        .into_iter()
                        .map(|c| Cont { insert: c.insert, first_word: c.first_word, strong: c.strong, dominant: c.share >= jnana_db::suggest::DOMINANT_SHARE, time: Some(when(c.last_run, now)) })
                        .collect(),
                    recent: recent
                        .into_iter()
                        .map(|q| Recent { sql: q.sql, name: q.name, hits: q.hits, time: Some(when(q.last_run, now)) })
                        .collect(),
                    statement: statement.clone(),
                    sure,
                };
                let mut model = Suggest::build(&text, caret, &prefix, found, on);
                if invoked && !model.is_empty() {
                    model.key(Key::Open);
                }
                t.suggest.model = model;
                t.suggest.connection = connection;
                t.sync_strike(cx);
                cx.notify();
            });
        }));
    }

    /// A key caught before the editor: stops it there when taken.
    pub(super) fn suggest_capture(&mut self, key: Key, window: &mut Window, cx: &mut Context<Self>) {
        if self.suggest_key(key, window, cx) {
            cx.stop_propagation();
        }
    }

    /// A key the suggestions may take. Returns whether it did (the editor
    /// then does not see it).
    pub(super) fn suggest_key(&mut self, key: Key, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.editor.focus_handle(cx).is_focused(window) {
            return false;
        }
        if key == Key::Open && !self.suggest_current(cx) {
            self.fetch_suggestions(true, window, cx);
            return true;
        }
        if !self.suggest_current(cx) {
            return false;
        }
        let effect = self.suggest.model.key(key);
        if key == Key::Escape {
            // Dismissed: a refresh on its way must not reopen it.
            self.suggest.pending = None;
        }
        self.sync_strike(cx);
        cx.notify();
        self.apply_suggest_effect(effect, window, cx)
    }

    fn apply_suggest_effect(&mut self, effect: Effect, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match effect {
            Effect::Pass => false,
            Effect::Handled => true,
            Effect::Fetch => {
                self.fetch_suggestions(true, window, cx);
                true
            }
            Effect::Edit { range, text, took } => {
                match took {
                    Some(Took::Tab) => self.bump_hint_use(HintKey::Tab, cx),
                    Some(Took::All) => self.bump_hint_use(HintKey::TakeAll, cx),
                    None => {
                        // A row went in: the list is done.
                        self.suggest.model = Suggest::none();
                        self.sync_strike(cx);
                    }
                }
                self.editor.update(cx, |editor, cx| {
                    editor.set_selected_range(range, cx);
                    editor.replace(text, window, cx);
                });
                true
            }
        }
    }

    /// A click on row `ix`: inserts it (a whole query replaces the statement).
    pub(super) fn click_suggestion(&mut self, effect: Effect, at: &(String, usize), window: &mut Window, cx: &mut Context<Self>) {
        {
            let editor = self.editor.read(cx);
            if editor.value().as_ref() != at.0 || editor.cursor() != at.1 {
                return;
            }
        }
        self.apply_suggest_effect(effect, window, cx);
        self.editor.focus_handle(cx).focus(window, cx);
    }

    /// Strikes through the statement a chosen whole query would replace.
    fn sync_strike(&mut self, cx: &mut Context<Self>) {
        let model = &self.suggest.model;
        match model.chosen_row() {
            Some(Row::Query { .. }) => {
                let muted = cx.theme().muted_foreground;
                let style = HighlightStyle {
                    color: Some(muted),
                    strikethrough: Some(StrikethroughStyle { thickness: px(1.), color: Some(muted) }),
                    ..HighlightStyle::default()
                };
                let range = model.statement();
                self.suggest.strike.set(vec![TextDecoration::new(range, style)], cx);
            }
            _ => self.suggest.strike.clear(cx),
        }
    }

    /// The grey text and its keys over the editor, right after the caret.
    pub(super) fn render_ghost(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.editor.focus_handle(cx).is_focused(window) || !self.suggest_current(cx) || self.composing(window, cx) {
            return None;
        }
        let model = &self.suggest.model;
        // Only at a line's end: text after the caret would sit under it.
        if !at_line_end(model.text(), model.caret()) {
            return None;
        }
        let hints = AppPrefs::global(cx).suggestions().key_hints;
        let uses = self.hint_uses(cx);
        let parts = ghost_parts(&self.suggest.model, hints, uses, false);
        if parts.is_empty() {
            return None;
        }
        // The line with its end keycap; without it for a long line; and
        // the text alone, cut at the editor's edge, when even that runs out.
        let lines: Vec<AnyElement> = ghost_variants(&parts).iter().map(|p| ghost_line(p, cx)).collect();
        let editor = self.editor.clone();
        Some(
            canvas(
                move |bounds, window, cx| place_at_caret(&editor, lines, bounds, window, cx),
                |_, ghost, window, cx| {
                    if let Some((mask, mut ghost)) = ghost {
                        window.with_content_mask(Some(ContentMask { bounds: mask }), |window| ghost.paint(window, cx));
                    }
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .into_any_element(),
        )
    }

    /// The list under the caret's line, in the editor's font, its rows'
    /// text in register with the line.
    pub(super) fn render_suggestion_list(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.editor.focus_handle(cx).is_focused(window) || !self.suggest_current(cx) {
            return None;
        }
        let model = &self.suggest.model;
        if model.rows().is_empty() {
            return None;
        }
        let text = model.text().to_string();
        let caret = model.caret();
        let start = line_start(&text, caret);
        let line_bounds = self.editor.read(cx).range_to_bounds(&(start..start))?;
        let caret_bounds = self.editor.read(cx).range_to_bounds(&(caret..caret))?;
        let typed = text[start..caret].trim_end_matches(['\r']).to_string();
        let connection_name: SharedString = self
            .connection(cx)
            .and_then(|id| jnana_connections::ConnectionRegistry::global(cx).read(cx).profile(id).map(|p| p.display_name()))
            .unwrap_or_default()
            .into();
        // Inside the editor: with the line scrolled sideways, the list starts
        // at the editor's text edge and the hidden part of the line is cut.
        let (input, scroll_x) = {
            let e = self.editor.read(cx);
            (e.input_bounds(), e.scroll_offset().x)
        };
        let rem = window.rem_size();
        let inset = jnana_ui::SUGGESTION_ROW_INSET.to_pixels(rem);
        let frame = list_frame(ListGeometry {
            line_x: line_bounds.origin.x.into(),
            caret_x: caret_bounds.origin.x.into(),
            scroll_x: scroll_x.into(),
            editor_left: input.left().into(),
            editor_right: input.right().into(),
            inset: inset.into(),
            min_width: rems(LIST_WIDTH_REMS).to_pixels(rem).into(),
            max_width: rems(LIST_MAX_REMS).to_pixels(rem).into(),
            chars: typed.chars().count(),
        });
        let shown_typed = cut_typed(&typed, frame.skip);
        // Characters a row's text has before its where and when columns.
        let char_w = if caret_bounds.origin.x > line_bounds.origin.x && !typed.is_empty() {
            f32::from(caret_bounds.origin.x - line_bounds.origin.x) / typed.chars().count() as f32
        } else {
            AppPrefs::global(cx).prefs().editor_font_size * 0.6
        };
        let row_chars = ((frame.width - f32::from(rems(ROW_SIDE_REMS).to_pixels(rem))) / char_w.max(1.)).max(0.) as usize;
        let chosen = model.chosen();
        let me = cx.entity().downgrade();
        let mut list = SuggestionList::new();
        let mut has_history = false;
        let only_queries = model.rows().iter().all(Row::is_query);
        for (ix, row) in model.rows().iter().enumerate() {
            if model.split() == Some(ix) {
                list = list.child(SuggestionRule);
            }
            let me = me.clone();
            // The edit is taken now, with the text and caret it is for: a
            // click must not depend on a model a focus change may clear.
            let effect = model.insert_row(ix);
            let at = (text.clone(), caret);
            let click = move |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut App| {
                let Some(effect) = effect.clone() else { return };
                _ = me.update(cx, |t, cx| t.click_suggestion(effect, &at, window, cx));
            };
            let selected = chosen == Some(ix);
            let id = ("suggestion", row_id(row));
            let element = match row {
                Row::Word { typed: prefix, inserted, kind, .. } => {
                    // Just the word: its typed letters dimmed (board W).
                    let (dim, ink) = word_row_text(prefix, inserted);
                    SuggestionRow::word(id, dim, ink, kind.clone())
                        .selected(selected)
                        .on_click(click)
                        .into_any_element()
                }
                Row::Cont { insert, time, .. } => {
                    has_history = true;
                    SuggestionRow::continuation(id, fit_typed(&shown_typed, insert.chars().count(), row_chars), insert.clone())
                        .place(Some(connection_name.clone()))
                        .time(time.clone().map(SharedString::from))
                        .selected(selected)
                        .on_click(click)
                        .into_any_element()
                }
                Row::Query { sql, name, hits, time } => {
                    has_history = true;
                    let row = QueryRow::new(id, sql.clone())
                        .name(name.clone().map(SharedString::from))
                        .place(Some(connection_name.clone()))
                        .time(time.clone().map(SharedString::from))
                        .suggestion()
                        .selected(selected)
                        .on_click(click);
                    let row = match name {
                        Some(name) => row.name_matches(char_hits(name, hits)),
                        // Hits are on the SQL as written; the row shows it on one line.
                        None => row.sql_matches_as_written(char_hits(sql, hits)),
                    };
                    row.into_any_element()
                }
            };
            list = list.child(element);
        }
        let source = if has_history { format!("History from {connection_name}") } else { connection_name.to_string() };
        let keys = match model.chosen_row() {
            Some(Row::Query { .. }) => SuggestionFooter::REPLACE,
            Some(_) => SuggestionFooter::CHOSEN,
            // No grey text: Tab and → are the editor's, so only ↓ and Esc.
            None if only_queries || model.grey().is_none() => SuggestionFooter::QUERIES,
            None => SuggestionFooter::IDLE,
        };
        let list = list.footer(SuggestionFooter::new(source).keys(keys));
        let font = AppPrefs::global(cx).prefs().editor_font_size;
        let mono = cx.theme().mono_font_family.clone();
        let at = point(px(frame.x), caret_bounds.bottom() + px(2.));
        let width = px(frame.width);
        Some(
            deferred(
                anchored()
                    .position_mode(AnchoredPositionMode::Window)
                    .position(at)
                    .snap_to_window_with_margin(px(8.))
                    .child(
                        div()
                            .w(width)
                            .font_family(mono)
                            .text_size(px(font))
                            // A press on the list stays with it: the tab root
                            // must not take focus from the editor.
                            .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .child(list),
                    ),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }
}

/// The grey line: runs in the editor's font, keycaps between.
fn ghost_line(parts: &[GhostPart], cx: &App) -> AnyElement {
    let colors = jnana_ui::ghost_colors(cx);
    let theme = cx.theme();
    let font_size = px(AppPrefs::global(cx).prefs().editor_font_size);
    let line = h_flex().flex_none().items_center().font_family(theme.mono_font_family.clone()).text_size(font_size).whitespace_nowrap();
    parts
        .iter()
        .fold(line, |line, part| match part {
            GhostPart::First(t) => line.child(div().text_color(colors.first()).child(SharedString::from(t.clone()))),
            GhostPart::Rest(t) => line.child(div().text_color(colors.rest()).child(SharedString::from(t.clone()))),
            GhostPart::Key(k, shortened) => line.child(GhostKey::new(*k).shortened(*shortened)),
            GhostPart::Label(l) => line.child(HintLabel::new(*l)),
        })
        .into_any_element()
}

/// The grey line's variants, widest first: as is; without the end keycap;
/// the text alone (no keycaps).
pub(crate) fn ghost_variants(parts: &[GhostPart]) -> Vec<Vec<GhostPart>> {
    let mut short = parts.to_vec();
    if matches!(short.last(), Some(GhostPart::Key(SuggestKey::TakeAll, _))) {
        short.pop();
    }
    let text: Vec<GhostPart> = parts.iter().filter(|p| matches!(p, GhostPart::First(_) | GhostPart::Rest(_))).cloned().collect();
    vec![parts.to_vec(), short, text]
}

/// Which variant to draw at `x` (see [`ghost_variants`]): the first whose
/// width fits before `right`; else the last, the text alone, cut there.
pub(crate) fn ghost_fit(x: f32, widths: &[f32], right: f32) -> usize {
    widths.iter().position(|w| x + w <= right).unwrap_or(widths.len().saturating_sub(1))
}

/// Lays the grey line out right after the caret, centred on its line: the
/// widest variant that fits before the editor's right edge. Returns it with
/// the mask it is painted in: the editor's visible text area.
fn place_at_caret(
    editor: &Entity<EditorState>,
    mut lines: Vec<AnyElement>,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) -> Option<(Bounds<Pixels>, AnyElement)> {
    let (caret, input) = {
        let state = editor.read(cx);
        let at = state.cursor();
        (state.range_to_bounds(&(at..at))?, state.input_bounds())
    };
    let mask = bounds.intersect(&input);
    if caret.bottom() < mask.top() || caret.top() > mask.bottom() || lines.is_empty() {
        return None;
    }
    let x = caret.origin.x + caret.size.width;
    // The caret's own left edge is visible text: the grey text never starts
    // left of it, so masking from there keeps it off the gutter.
    let mask = Bounds::from_corners(point(x.max(mask.left()), mask.top()), mask.bottom_right());
    window.with_content_mask(Some(ContentMask { bounds: mask }), |window| {
        let sizes: Vec<_> = lines.iter_mut().map(|l| l.layout_as_root(AvailableSpace::min_size(), window, cx)).collect();
        let widths: Vec<f32> = sizes.iter().map(|s| s.width.into()).collect();
        let ix = ghost_fit(x.into(), &widths, mask.right().into());
        let mut line = lines.swap_remove(ix);
        let size = sizes[ix];
        line.prepaint_at(point(x, caret.origin.y + (caret.size.height - size.height) / 2.), window, cx);
        Some((mask, line))
    })
}

/// Whether `new` is `old` with text typed (or deleted) right before
/// `caret`: what typing, a paste or taking a suggestion does; not an edit
/// made elsewhere in the text.
pub(crate) fn typed_at_caret(old: &str, new: &str, caret: usize) -> bool {
    let (Some(before), Some(after)) = (new.get(..caret), new.get(caret..)) else { return false };
    if new.len() >= old.len() {
        // Inserted: the `new.len() - old.len()` bytes before the caret.
        let Some(kept) = caret.checked_sub(new.len() - old.len()).and_then(|k| new.get(..k)) else { return false };
        old.len() == kept.len() + after.len() && old.starts_with(kept) && old.ends_with(after)
    } else {
        // Deleted at the caret.
        old.starts_with(before) && old.ends_with(after) && before.len() + after.len() <= old.len()
    }
}

/// A continuation row's typed part, cut from the left when the row would
/// not show what it inserts: the insert keeps its room in `room` characters
/// and the typed part keeps at least its last 12.
pub(crate) fn fit_typed(typed: &str, insert_chars: usize, room: usize) -> String {
    let n = typed.chars().count();
    if n + insert_chars <= room {
        return typed.to_string();
    }
    let keep = room.saturating_sub(insert_chars).max(12).min(n);
    if keep == n {
        return typed.to_string();
    }
    let tail: String = typed.chars().skip(n - keep + 1).collect();
    format!("…{tail}")
}

/// A word row's text: the typed letters (dimmed), then the rest.
pub(crate) fn word_row_text(typed: &str, inserted: &str) -> (String, String) {
    (typed.to_string(), inserted.to_string())
}

/// What [`list_frame`] reads, in window pixels.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ListGeometry {
    /// The caret line's start (moves left as the editor scrolls).
    pub line_x: f32,
    pub caret_x: f32,
    /// The editor's horizontal scroll offset (0 or less).
    pub scroll_x: f32,
    pub editor_left: f32,
    pub editor_right: f32,
    /// The rows' inner left padding.
    pub inset: f32,
    pub min_width: f32,
    pub max_width: f32,
    /// Characters from the line's start to the caret.
    pub chars: usize,
}

/// Where the list goes: its left `x`, its `width`, and how many characters
/// of the typed line its continuation rows leave out (hidden left of the
/// editor's text edge).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ListFrame {
    pub x: f32,
    pub width: f32,
    pub skip: usize,
}

/// The list inside the editor: under the line's start, or with the line
/// scrolled sideways, at the text area's left edge; never wider than the
/// room left to the editor's right edge.
pub(crate) fn list_frame(g: ListGeometry) -> ListFrame {
    // Unscrolled, the line starts at the text area's left edge.
    let text_left = g.line_x - g.scroll_x;
    let left = g.line_x.max(text_left);
    let x = (left - g.inset).max(g.editor_left);
    let room = (g.editor_right - x).max(0.);
    let width = room.min(g.max_width).max(g.min_width.min(room));
    let skip = if left > g.line_x && g.chars > 0 && g.caret_x > g.line_x {
        let char_w = (g.caret_x - g.line_x) / g.chars as f32;
        (((left - g.line_x) / char_w).ceil() as usize).min(g.chars)
    } else {
        0
    };
    ListFrame { x, width, skip }
}

/// The typed line with its first `skip` characters hidden: an ellipsis
/// stands for the first one kept, so the rest stays in register.
pub(crate) fn cut_typed(typed: &str, skip: usize) -> String {
    if skip == 0 {
        return typed.to_string();
    }
    let rest: String = typed.chars().skip(skip + 1).collect();
    format!("…{rest}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use lsp_types::CompletionItemKind;
    use crate::suggest::{Cont, Found, Recent, Switches};

    fn segment() -> Suggest {
        let text = "select id, total from orders where ";
        let insert = "status = 'paid' and placed_at >= now()";
        let found = Found {
            continuations: vec![Cont { insert: insert.into(), first_word: 0..6, strong: true, dominant: true, time: None }],
            recent: vec![Recent { sql: "select 1".into(), name: None, hits: vec![], time: None }],
            statement: 0..text.len(),
            ..Found::default()
        };
        Suggest::build(text, text.len(), "", found, Switches::default())
    }

    fn geometry() -> ListGeometry {
        // A 10 px font: the line at 100, the caret 30 characters in, the
        // editor from 60 to 1000.
        ListGeometry {
            line_x: 100.,
            caret_x: 400.,
            scroll_x: 0.,
            editor_left: 60.,
            editor_right: 1000.,
            inset: 12.,
            min_width: 640.,
            max_width: 1080.,
            chars: 30,
        }
    }

    #[test]
    fn typing_is_an_edit_at_the_caret() {
        assert!(typed_at_caret("select", "select ", 7));
        assert!(typed_at_caret("all", "alll", 3), "a repeated letter");
        assert!(typed_at_caret("select x", "select ", 7), "a backspace");
        assert!(typed_at_caret("select ", "select status", 13), "a word taken");
        // A run's name comment above the statement: not typing.
        let sql = "select * from orders";
        assert!(!typed_at_caret(sql, &format!("-- jnana: Paid\n{sql}"), 15 + sql.len()));
        assert!(!typed_at_caret("", sql, 0), "text loaded");
    }

    #[test]
    fn a_word_row_is_the_word_with_its_typed_letters_dimmed() {
        // Board W(have, ins): not the line before it.
        assert_eq!(word_row_text("ord", "ers"), ("ord".to_string(), "ers".to_string()));
        assert_eq!(word_row_text("", "status"), (String::new(), "status".to_string()));
    }

    #[test]
    fn the_list_stays_inside_the_editor() {
        // Unscrolled: under the line's start, as wide as there is room.
        let f = list_frame(geometry());
        assert_eq!(f, ListFrame { x: 88., width: 912., skip: 0 });
        // Scrolled 200 px sideways: the line starts at -100, off the editor;
        // the list stays at the text edge and the hidden 20 characters go.
        let f = list_frame(ListGeometry { line_x: -100., caret_x: 200., scroll_x: -200., ..geometry() });
        assert_eq!(f.x, 88.);
        assert!(f.x >= 60. && f.x + f.width <= 1000.);
        assert_eq!(f.skip, 20);
        assert_eq!(cut_typed("abcdefghij", 3), "…efghij");
        assert_eq!(cut_typed("abc", 0), "abc");
        // A long line: the typed part gives way so the insert shows.
        assert_eq!(fit_typed("select a", 3, 40), "select a");
        let typed = "x".repeat(100);
        let fitted = fit_typed(&typed, 20, 60);
        assert_eq!(fitted.chars().count(), 40);
        assert!(fitted.starts_with('…'));
        assert_eq!(fit_typed(&typed, 80, 60).chars().count(), 12, "at least 12 kept");
        // A narrow editor: never wider than it.
        let f = list_frame(ListGeometry { editor_right: 500., ..geometry() });
        assert_eq!(f.x + f.width, 500.);
    }

    #[test]
    fn grey_text_drops_keycaps_before_running_past_the_edge() {
        let parts = ghost_parts(&segment(), true, HintUses::default(), false);
        let v = ghost_variants(&parts);
        assert_eq!(v.len(), 3);
        assert!(!matches!(v[1].last(), Some(GhostPart::Key(SuggestKey::TakeAll, _))), "no end keycap");
        assert!(v[2].iter().all(|p| !matches!(p, GhostPart::Key(..))), "the text alone");
        let widths = [300., 260., 220.];
        assert_eq!(ghost_fit(100., &widths, 1000.), 0);
        assert_eq!(ghost_fit(720., &widths, 1000.), 1);
        assert_eq!(ghost_fit(760., &widths, 1000.), 2);
        assert_eq!(ghost_fit(900., &widths, 1000.), 2, "the text alone, cut at the edge");
    }

    #[test]
    fn hints_are_keys_at_their_stops() {
        let s = segment();
        let parts = ghost_parts(&s, true, HintUses::default(), false);
        assert_eq!(parts[0], GhostPart::First("status".into()));
        assert_eq!(parts[1], GhostPart::Key(SuggestKey::Tab, false));
        assert!(matches!(&parts[2], GhostPart::Rest(r) if r.starts_with(" = 'paid'")));
        assert_eq!(parts[3], GhostPart::Key(SuggestKey::TakeAll, false));
        // Hints off: the text alone.
        assert!(ghost_parts(&s, false, HintUses::default(), false).iter().all(|p| !matches!(p, GhostPart::Key(..))));
        // Ten uses: marks at the same stops.
        let learned = HintUses { tab: 10, take_all: 10 };
        assert_eq!(ghost_parts(&s, true, learned, false)[1], GhostPart::Key(SuggestKey::Tab, true));
    }

    #[test]
    fn a_chosen_row_and_a_chosen_query_change_the_hints() {
        let mut s = segment();
        s.key(Key::Down);
        let parts = ghost_parts(&s, true, HintUses::default(), false);
        assert!(matches!(&parts[0], GhostPart::Rest(r) if r.starts_with("status")));
        assert!(parts.contains(&GhostPart::Key(SuggestKey::Enter, false)));
        assert_eq!(parts.last(), Some(&GhostPart::Label("insert")));
        s.key(Key::Down);
        assert_eq!(ghost_parts(&s, true, HintUses::default(), false), vec![GhostPart::Key(SuggestKey::Enter, false), GhostPart::Label("replaces")]);
    }

    #[test]
    fn line_ends_kinds_times_and_hits() {
        assert!(at_line_end("select 1  \nselect 2", 8));
        assert!(!at_line_end("select 1 from", 8));
        assert_eq!(kind_word(Some(CompletionItemKind::KEYWORD), None), "keyword");
        assert_eq!(kind_word(Some(CompletionItemKind::STRUCT), Some("table in public")), "table");
        assert_eq!(kind_word(Some(CompletionItemKind::STRUCT), Some("table · often used")), "table · often used");
        assert_eq!(kind_word(Some(CompletionItemKind::FIELD), Some("int4 · orders")), "column");
        assert_eq!(char_hits("orders", &[0, 1, 4]), vec![0..2, 4..5]);
        let now = chrono::Local::now();
        assert_eq!(when(now.with_timezone(&chrono::Utc), now), now.format("%H:%M").to_string());
    }
}
