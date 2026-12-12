//! The prompt's suggestions (phase 13c): feeding [`crate::suggest`] from
//! the prompt and its sources, and applying what its keys do. Drawing the
//! grey text and the upward list follows 13b's rendering approach.
//!
//! - SQL at the prompt: grey text and the two-group list.
//! - File paths after `\i`, `@`, `source`… and the client's `\` commands
//!   keep today's completion menu and Tab ([`crate::complete`]).

use std::time::Duration;

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::input::{Position, TextDecoration, TextDecorationCollection};
use gpui_kit::{App, AppContext as _, Context, HighlightStyle, StrikethroughStyle, Task, Window, px};
use jnana_db::Engine;

use super::TerminalTab;
use crate::suggest::{Effect, Found, Key, Row, RowKind, Suggest, Switches};

/// The pause after typing before suggestions are fetched afresh.
const PAUSE: Duration = Duration::from_millis(120);
/// Rows asked of each source (the model shows fewer).
const ASK: usize = 8;
/// Often used tables: the window and how many (phase 11d).
const OFTEN_DAYS: u32 = 90;
const OFTEN_LIMIT: usize = 50;

/// The prompt's suggestion state.
#[derive(Default)]
pub(crate) struct PromptSuggest {
    pub model: Suggest,
    /// The fetch waiting for a pause (dropping it cancels it).
    pending: Option<Task<()>>,
    /// How often Tab and take-all took grey text (hint shortening); read
    /// from the store on first use.
    uses: Option<jnana_db::HintUses>,
    /// The strike-through over the statement a chosen whole query would
    /// replace (made on first use; empty otherwise).
    strike: Option<TextDecorationCollection>,
    struck: bool,
    /// Double-quoted identifiers put back in ink (Phase 18 QA T10), and
    /// the text they were found in.
    ink: Option<TextDecorationCollection>,
    inked: Option<(String, gpui_kit::Hsla)>,
    /// The switches the suggestions were last made with (a Preferences
    /// change that touches them rebuilds; others are ignored).
    on: Option<Switches>,
    /// Where the list opened when last drawn (below the prompt: no room
    /// above); ↑ and ↓ follow it.
    pub below: std::rc::Rc<std::cell::Cell<bool>>,
}

/// What a chosen whole query shows (test support): the statement it would
/// replace struck through, and the footer's keys.
#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReplaceShown {
    pub struck: bool,
    pub footer: crate::suggest::FooterKeys,
}

#[cfg(any(test, feature = "test-support"))]
impl TerminalTab {
    /// Where the prompt's suggestion list opened when last drawn; `None`
    /// while no list shows.
    pub fn suggestion_list_direction(&self) -> Option<crate::suggest::ListDirection> {
        use crate::suggest::ListDirection;
        if self.suggest.model.rows().is_empty() {
            return None;
        }
        Some(if self.suggest.below.get() { ListDirection::Down } else { ListDirection::Up })
    }

    /// With a whole query chosen in the list: whether the statement it
    /// would replace is struck through, and the footer's keys. `None` when
    /// no whole query is chosen.
    pub fn suggestion_replace_shown(&self) -> Option<ReplaceShown> {
        self.suggest.model.replaces()?;
        Some(ReplaceShown { struck: self.suggest.struck, footer: self.suggest.model.footer_keys(self.suggest.below.get()) })
    }
}

/// What completes at the prompt now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Mode {
    /// SQL: grey text and the list.
    Sql,
    /// A file path or a client command: today's completion menu and Tab.
    Classic,
}

/// Where the statement at the end of `before` starts: after the last
/// finished statement (a fresh one after `;` starts at the end).
pub(crate) fn statement_start(before: &str, engine: Engine) -> usize {
    let ranges = jnana_db::sql::split_with_ranges(before, engine);
    match ranges.last() {
        Some(last) if before[last.end..].trim_start().starts_with(';') => before.len(),
        Some(last) => last.start,
        None => before.len() - before.trim_start().len(),
    }
}

/// Where the statement at the caret ends in the whole prompt (before its
/// `;`): a chosen whole query replaces `start..` this, and the separator
/// and the statements after it stay. At least the caret.
pub(crate) fn statement_end(text: &str, start: usize, caret: usize, engine: Engine) -> usize {
    let rest = &text[start..];
    jnana_db::sql::split_with_ranges(rest, engine)
        .into_iter()
        .next()
        // A statement that starts past the caret is the next one.
        .filter(|r| start + r.start <= caret)
        .map_or(caret, |r| start + r.end)
        .max(caret)
}

/// A recent query's SQL as the list offers it: its matching statement
/// (see [`matching_statement`]); a run matched by its name, with no
/// statement that matches, whole; else not offered.
pub(crate) fn recent_sql(sql: &str, name: Option<&str>, typed: &str, engine: Engine) -> Option<String> {
    let squash = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    matching_statement(sql, typed, engine).or_else(|| name.filter(|n| squash(n).contains(&squash(typed))).map(|_| sql.trim().to_string()))
}

/// A history continuation cut at the end of its statement: `insert`
/// continues `typed` (the statement so far), and nothing after the next
/// top-level `;` is offered (one in a string, a comment or a dollar quote
/// doesn't count). `None` when nothing of this statement is left.
pub(crate) fn clip_continuation(typed: &str, insert: &str, engine: Engine) -> Option<String> {
    let full = format!("{typed}{insert}");
    let typed_end = typed.trim_end().len();
    let end = jnana_db::sql::split_with_ranges(&full, engine).into_iter().find(|r| r.end >= typed_end).map_or(full.len(), |r| r.end);
    let clipped = full.get(typed.len()..end.max(typed.len()))?.trim_end();
    (!clipped.trim().is_empty()).then(|| clipped.to_string())
}

/// A recent query as one statement: a run that held several is offered
/// only as the statement that matches what is typed (the first that starts
/// with it, else the first that contains it); `None` when none does.
pub(crate) fn matching_statement(sql: &str, typed: &str, engine: Engine) -> Option<String> {
    let statements: Vec<&str> = jnana_db::sql::split_with_ranges(sql, engine).into_iter().map(|r| sql[r].trim()).filter(|s| !s.is_empty()).collect();
    if statements.len() <= 1 {
        return Some(statements.first().map_or_else(|| sql.trim().to_string(), |s| s.to_string()));
    }
    let squash = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    let want = squash(typed);
    statements
        .iter()
        .find(|s| squash(s).starts_with(&want))
        .or_else(|| statements.iter().find(|s| squash(s).contains(&want)))
        .map(|s| s.to_string())
}

/// The footer's source line, with the platform's keycap as the banner
/// writes it: "⌃R" on macOS, "Ctrl+R" elsewhere.
pub(crate) fn footer_source(mac: bool) -> String {
    format!("{} searches all your history", if mac { "⌃R" } else { "Ctrl+R" })
}

/// The mode for the text before the caret.
pub(crate) fn mode(engine: Engine, before: &str) -> Mode {
    let line = before.rsplit('\n').next().unwrap_or("").trim_start();
    let lower = line.to_ascii_lowercase();
    if crate::complete::is_file_command(engine, &lower) || line.starts_with('\\') {
        Mode::Classic
    } else {
        Mode::Sql
    }
}

impl TerminalTab {
    /// The prompt's suggestions as they stand (drawn by the view; read by
    /// tests).
    pub fn suggestions(&self) -> &Suggest {
        &self.suggest.model
    }

    /// Preferences' switches for the prompt; `None` when suggestions are
    /// off in the terminal.
    fn switches(cx: &App) -> Option<Switches> {
        let p = api::prefs(cx);
        p.terminal.then_some(Switches { grey: p.grey, words: p.words, history: p.history, key_hints: p.key_hints })
    }

    fn text_and_caret(&self, cx: &App) -> (String, usize) {
        let e = self.editor.read(cx);
        let text = e.text().to_string();
        let caret = e.cursor().min(text.len());
        (text, caret)
    }

    fn classic(&self, cx: &App) -> bool {
        let (text, caret) = self.text_and_caret(cx);
        mode(self.engine, &text[..caret]) == Mode::Classic
    }

    /// Hands `key` to the suggestions first; whether they used it (else the
    /// key does what it does today).
    pub(super) fn suggest_key(&mut self, key: Key, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let handled = self.apply_suggest_key(key, window, cx);
        self.sync_strike(cx);
        handled
    }

    fn apply_suggest_key(&mut self, key: Key, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if Self::switches(cx).is_none() || self.classic(cx) {
            return false;
        }
        // The caret can move with no change to the text (← →, a click), so
        // no event says so: suggestions made for another caret are dropped
        // here, and the key does what it does with nothing suggested.
        let (text, caret) = self.text_and_caret(cx);
        if !self.suggest.model.is_empty() && !self.suggest.model.is_for(&text, caret) {
            self.suggest.model = Suggest::none();
            self.suggest.pending = None;
        }
        self.suggest.model.set_below(self.suggest.below.get());
        let effect = self.suggest.model.key(key);
        // Esc hid the list or cleared the grey text: a fetch on its way
        // must not bring them back.
        if key == Key::Escape && effect == Effect::Handled {
            self.suggest.pending = None;
        }
        // Hint shortening counts the keys that took grey text.
        if let Effect::Insert(_) = &effect {
            self.bump_hint_use(if key == Key::Tab { jnana_db::HintKey::Tab } else { jnana_db::HintKey::TakeAll }, cx);
        }
        match effect {
            Effect::Pass => {
                cx.notify();
                false
            }
            Effect::Handled => {
                cx.notify();
                true
            }
            Effect::Insert(text) => {
                self.editor.update(cx, |e, cx| e.insert(text, window, cx));
                // The prompt's own insert raises no change: it is typing
                // through the grey text, so the rest stays.
                let (text, caret) = self.text_and_caret(cx);
                if !self.suggest.model.typed(&text, caret) {
                    self.schedule_suggestions(cx);
                }
                cx.notify();
                true
            }
            Effect::Replace { range, text } => {
                let (now, _) = self.text_and_caret(cx);
                let (start, end) = (range.start.min(now.len()), range.end.min(now.len()));
                let new = format!("{}{text}{}", &now[..start], &now[end..]);
                let at = &new[..start + text.len()];
                let line = at.matches('\n').count() as u32;
                let character = at.rsplit('\n').next().map_or(0, |l| l.encode_utf16().count()) as u32;
                self.editor.update(cx, |e, cx| {
                    e.set_value(new, window, cx);
                    e.set_cursor_position(Position { line, character }, window, cx);
                });
                self.suggest.model = Suggest::none();
                self.schedule_suggestions(cx);
                cx.notify();
                true
            }
            Effect::Fetch => {
                self.fetch_suggestions(true, cx);
                true
            }
        }
    }

    /// Preferences changed: with the terminal's suggestions off, nothing is
    /// shown (the model, the grey text and a fetch on its way all go); with
    /// other switches, what shows is made again with them.
    pub(super) fn on_suggest_prefs(&mut self, cx: &mut Context<Self>) {
        let on = Self::switches(cx);
        if on == self.suggest.on {
            return;
        }
        self.suggest.on = on;
        let shown = !self.suggest.model.is_empty();
        self.clear_suggestions(cx);
        if on.is_some() && shown {
            self.fetch_suggestions(false, cx);
        }
        cx.notify();
    }

    /// History was cleared for this connection: rows from it go at once
    /// (made again from what is left).
    pub(super) fn on_history_cleared(&mut self, cx: &mut Context<Self>) {
        let shown = !self.suggest.model.is_empty();
        self.clear_suggestions(cx);
        if shown {
            self.fetch_suggestions(false, cx);
        }
        cx.notify();
    }

    /// The user typed at the prompt: typing through the grey text keeps it;
    /// anything else hides both until the next pause, then they're fetched
    /// afresh.
    pub(super) fn suggest_typed(&mut self, cx: &mut Context<Self>) {
        if Self::switches(cx).is_none() {
            return;
        }
        let (text, caret) = self.text_and_caret(cx);
        if !self.suggest.model.typed(&text, caret) {
            self.suggest.model = Suggest::none();
        }
        self.sync_strike(cx);
        self.schedule_suggestions(cx);
    }

    /// Puts the prompt's double-quoted identifiers in ink (Phase 18 QA
    /// T10): the grammar reads `"id"` as a literal. Redone only when the
    /// prompt's text changed; called each frame.
    pub(super) fn sync_quoted_ink(&mut self, cx: &mut Context<Self>) {
        const MAX_BYTES: usize = 256 * 1024;
        let text = self.input(cx);
        let fg = cx.theme().foreground;
        if self.suggest.inked.as_ref().is_some_and(|(t, c)| *t == text && *c == fg) {
            return;
        }
        let ranges = if text.len() <= MAX_BYTES { crate::highlight::quoted_idents(&text, self.engine) } else { Vec::new() };
        self.suggest.inked = Some((text, fg));
        if ranges.is_empty() && self.suggest.ink.is_none() {
            return;
        }
        let ink = match &self.suggest.ink {
            Some(s) => s.clone(),
            None => {
                let s = self.editor.update(cx, |e, cx| e.create_decorations_collection(Vec::new(), cx));
                self.suggest.ink = Some(s.clone());
                s
            }
        };
        let style = HighlightStyle { color: Some(fg), ..HighlightStyle::default() };
        ink.set(ranges.into_iter().map(|r| TextDecoration::new(r, style)).collect(), cx);
    }

    /// Strikes through the statement a chosen whole query would replace
    /// (board Terminal: Tab "replaces"); clears it otherwise.
    fn sync_strike(&mut self, cx: &mut Context<Self>) {
        let range = self.suggest.model.replaces();
        if range.is_none() && !self.suggest.struck {
            return;
        }
        let strike = match &self.suggest.strike {
            Some(s) => s.clone(),
            None => {
                let s = self.editor.update(cx, |e, cx| e.create_decorations_collection(Vec::new(), cx));
                self.suggest.strike = Some(s.clone());
                s
            }
        };
        match range {
            Some(range) => {
                let muted = cx.theme().muted_foreground;
                let style = HighlightStyle {
                    color: Some(muted),
                    // A hairline, as in the editor (13b).
                    strikethrough: Some(StrikethroughStyle { thickness: px(1.), color: Some(muted) }),
                    ..HighlightStyle::default()
                };
                strike.set(vec![TextDecoration::new(range, style)], cx);
                self.suggest.struck = true;
            }
            None => {
                strike.clear(cx);
                self.suggest.struck = false;
            }
        }
    }

    /// → : at the end of the caret's line, takes all of the grey text.
    pub(super) fn on_suggest_right(&mut self, _: &crate::SuggestRight, window: &mut Window, cx: &mut Context<Self>) {
        let (text, caret) = self.text_and_caret(cx);
        let at_end = text[caret..].split('\n').next().is_none_or(str::is_empty);
        if !(at_end && self.suggest_key(Key::RightAtEnd, window, cx)) {
            cx.propagate();
        }
    }

    /// ⌘→ / Ctrl+→: takes all of the grey text.
    pub(super) fn on_suggest_take_all(&mut self, _: &crate::SuggestTakeAll, window: &mut Window, cx: &mut Context<Self>) {
        if !self.suggest_key(Key::TakeAll, window, cx) {
            cx.propagate();
        }
    }

    /// Ctrl+Space / ⌥Esc: the list now, even before a word.
    pub(super) fn on_suggest_open(&mut self, _: &crate::SuggestOpen, window: &mut Window, cx: &mut Context<Self>) {
        if !self.suggest_key(Key::Open, window, cx) {
            cx.propagate();
        }
    }

    /// How often each key took grey text, from the store (once).
    fn hint_uses(&mut self, cx: &App) -> jnana_db::HintUses {
        *self.suggest.uses.get_or_insert_with(|| jnana_ui::AppPrefs::global(cx).store().map(|s| s.hint_uses()).unwrap_or_default())
    }

    /// One more use of `key`: kept here at once, written to the store off
    /// the UI thread.
    fn bump_hint_use(&mut self, key: jnana_db::HintKey, cx: &mut Context<Self>) {
        let mut uses = self.hint_uses(cx);
        match key {
            jnana_db::HintKey::Tab => uses.tab = uses.tab.saturating_add(1),
            jnana_db::HintKey::TakeAll => uses.take_all = uses.take_all.saturating_add(1),
        }
        self.suggest.uses = Some(uses);
        self.suggest.model.set_shortened(uses.shortened(jnana_db::HintKey::Tab), uses.shortened(jnana_db::HintKey::TakeAll));
        if let Some(store) = jnana_ui::AppPrefs::global(cx).store().cloned() {
            cx.background_spawn(async move {
                if let Err(e) = store.bump_hint_use(key) {
                    log::warn!("terminal: could not count a suggestion key: {e}");
                }
            })
            .detach();
        }
    }

    /// Jnana set the prompt (recall, ⌃R, an ask, after a run): nothing is
    /// suggested for text the user didn't type.
    pub(super) fn clear_suggestions(&mut self, cx: &mut Context<Self>) {
        self.suggest.model = Suggest::none();
        self.suggest.pending = None;
        self.sync_strike(cx);
    }

    fn schedule_suggestions(&mut self, cx: &mut Context<Self>) {
        self.suggest.pending = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAUSE).await;
            _ = this.update(cx, |t, cx| t.fetch_suggestions(false, cx));
        }));
    }

    /// Fetches suggestions for the prompt now: Words here (the catalog is in
    /// memory), History off the UI thread. `invoked`: Ctrl+Space or Tab
    /// asked, so even an empty word gets the list.
    pub(super) fn fetch_suggestions(&mut self, invoked: bool, cx: &mut Context<Self>) {
        let Some(on) = Self::switches(cx) else { return };
        self.suggest.on = Some(on);
        let (text, caret) = self.text_and_caret(cx);
        let before = &text[..caret];
        // History matches the statement at the caret, from its start: after
        // a `;` with nothing typed yet, nothing is suggested unless asked.
        let start = statement_start(before, self.engine);
        if mode(self.engine, before) == Mode::Classic || (!invoked && before[start..].trim().is_empty()) {
            self.suggest.model = Suggest::none();
            self.sync_strike(cx);
            cx.notify();
            return;
        }
        // Asked even with Words off: the model keeps the client's commands.
        let words: Vec<(String, String, std::ops::Range<usize>)> = {
            let (start, candidates) = crate::complete::candidates(self, before, invoked, cx);
            candidates.into_iter().map(|c| (c.insert.clone(), c.kind_word(), start..caret)).collect()
        };
        let end = statement_end(&text, start, caret, self.engine);
        let history = on.history.then(|| jnana_connections::StatementLog::global(cx).read(cx).history()).flatten();
        let (connection, engine) = (self.connection, self.engine);
        let typed = before[start..].to_string();
        let uses = self.hint_uses(cx);
        let fetch = cx.background_spawn(async move {
            let Some(h) = history else { return (Vec::new(), Vec::new(), Vec::new()) };
            let often: Vec<String> = h.often_used_tables(connection, OFTEN_DAYS, OFTEN_LIMIT).unwrap_or_default().into_iter().map(|t| t.table).collect();
            (api::continuations(&h, connection, &typed, engine, ASK), api::recent_matching(&h, connection, &typed, engine, ASK), often)
        });
        self.suggest.pending = Some(cx.spawn(async move |this, cx| {
            let (continuations, recent, often) = fetch.await;
            _ = this.update(cx, |t, cx| {
                // Only for the text it was asked for, and with the switches it
                // was asked with (suggestions turned off meanwhile: dropped).
                if t.text_and_caret(cx) != (text.clone(), caret) || Self::switches(cx) != Some(on) {
                    return;
                }
                let words = rank_words(words, &often);
                let mut model = Suggest::build_with(&text, caret, Found { words, continuations, recent, statement_start: start, statement_end: Some(end) }, on);
                model.set_shortened(uses.shortened(jnana_db::HintKey::Tab), uses.shortened(jnana_db::HintKey::TakeAll));
                if invoked && model.is_empty() {
                    model = Suggest::none();
                }
                t.suggest.model = model;
                t.sync_strike(cx);
                cx.notify();
            });
        }));
    }
}

/// Words as rows: tables History often uses first, with "table · often used".
fn rank_words(words: Vec<(String, String, std::ops::Range<usize>)>, often: &[String]) -> Vec<Row> {
    let is_often = |w: &str| often.iter().any(|t| t.eq_ignore_ascii_case(w));
    let mut seen = std::collections::HashSet::new();
    let (mut first, mut rest): (Vec<Row>, Vec<Row>) = (Vec::new(), Vec::new());
    for (text, kind, replace) in words {
        if !seen.insert(text.to_lowercase()) {
            continue;
        }
        if kind.starts_with("table") && is_often(&text) {
            first.push(Row { kind: RowKind::Word { kind: "table · often used".into() }, label: text.clone(), replace, text });
        } else {
            rest.push(Row { kind: RowKind::Word { kind }, label: text.clone(), replace, text });
        }
    }
    first.extend(rest);
    first
}

/// db-owner's Phase 13a in one place: `History::continuations` and
/// `History::recent_matching` (jnana_db::suggest), and Preferences'
/// `SuggestPrefs`.
mod api {
    use crate::suggest::{Cont, Recent};
    use gpui_kit::App;
    use jnana_db::{Engine, History};
    use uuid::Uuid;

    /// When a line last ran, as the row shows it: "07:12" today,
    /// "Yesterday", "Mon" this week, else "3 Dec" (as the editor's rows).
    pub fn when(at: chrono::DateTime<chrono::Utc>, now: chrono::DateTime<chrono::Local>) -> String {
        let at = at.with_timezone(&chrono::Local);
        match (now.date_naive() - at.date_naive()).num_days() {
            0 => at.format("%H:%M").to_string(),
            1 => "Yesterday".into(),
            2..=6 => at.format("%a").to_string(),
            _ => at.format("%-d %b").to_string(),
        }
    }

    pub fn prefs(cx: &App) -> jnana_db::SuggestPrefs {
        jnana_ui::AppPrefs::global(cx).suggestions()
    }

    /// The rest of the clause or line from this connection's History:
    /// `typed` is the statement from its start to the caret.
    pub fn continuations(h: &History, connection: Uuid, typed: &str, engine: Engine, limit: usize) -> Vec<Cont> {
        match h.continuations(connection, typed, engine, limit) {
            Ok(found) => found
                .into_iter()
                .filter_map(|c| {
                    let insert = super::clip_continuation(typed, &c.insert, engine)?;
                    Some(Cont { insert, strong: c.strong, time: Some(when(c.last_run, chrono::Local::now())) })
                })
                .collect(),
            Err(e) => {
                log::warn!("terminal: history continuations: {e}");
                Vec::new()
            }
        }
    }

    /// Whole recent queries of this connection, fuzzily matched.
    /// A run of several statements is offered only as its matching one
    /// (its fuzzy hits then no longer apply, so none are drawn).
    pub fn recent_matching(h: &History, connection: Uuid, typed: &str, engine: Engine, limit: usize) -> Vec<Recent> {
        match h.recent_matching(connection, typed, limit) {
            Ok(found) => {
                let mut seen = std::collections::HashSet::new();
                found
                    .into_iter()
                    .filter_map(|q| {
                        let sql = super::recent_sql(&q.sql, q.name.as_deref(), typed, engine)?;
                        let hits = if sql == q.sql { q.hits } else { Vec::new() };
                        seen.insert(sql.to_lowercase()).then(|| Recent { sql, name: q.name, hits, time: Some(when(q.last_run, chrono::Local::now())) })
                    })
                    .collect()
            }
            Err(e) => {
                log::warn!("terminal: recent queries: {e}");
                Vec::new()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_statement_at_the_caret_ends_before_its_separator() {
        let pg = Engine::Postgres;
        // CodeRabbit 4819368322: `select 9;` after it is never replaced.
        let text = "select 1;\nselect 9;";
        assert_eq!(super::statement_end(text, 0, 8, pg), 8);
        assert_eq!(super::statement_end(text, 0, 3, pg), 8, "from mid-statement to its end");
        let text = "select 1; sel";
        assert_eq!(super::statement_end(text, 10, 13, pg), 13);
        // An empty statement at the caret: the next one isn't it.
        let text = "select 1;\nselect 9;";
        assert_eq!(super::statement_end(text, 9, 9, pg), 9);
    }

    #[test]
    fn a_named_run_matched_by_its_name_stays_whole() {
        let pg = Engine::Postgres;
        let sql = "select 1; select 2";
        assert_eq!(super::recent_sql(sql, Some("Quokka report"), "quokka", pg).as_deref(), Some("select 1; select 2"));
        assert_eq!(super::recent_sql(sql, Some("Quokka report"), "select 2", pg).as_deref(), Some("select 2"), "a matching statement still wins");
        assert_eq!(super::recent_sql(sql, None, "quokka", pg), None);
    }

    #[test]
    fn a_continuation_stops_at_the_end_of_its_statement() {
        let pg = Engine::Postgres;
        assert_eq!(super::clip_continuation("select * from ord", "ers;select id, total from orders", pg).as_deref(), Some("ers"));
        assert_eq!(super::clip_continuation("select id, ", "total from orders where note = 'a;b' limit 3; select 1", pg).as_deref(), Some("total from orders where note = 'a;b' limit 3"), "a ; in a string doesn't end it");
        assert_eq!(super::clip_continuation("select ", "1 -- one; two\n, 2; select 3", pg).as_deref(), Some("1 -- one; two\n, 2"), "nor one in a comment");
        assert_eq!(super::clip_continuation("do ", "$$ begin; end $$; select 1", pg).as_deref(), Some("$$ begin; end $$"), "nor one in a dollar quote");
        assert_eq!(super::clip_continuation("select 1", "; select 2", pg), None, "nothing of this statement is left");
        assert_eq!(super::clip_continuation("select * from orders where ", "status = 'paid'", pg).as_deref(), Some("status = 'paid'"));
    }

    #[test]
    fn a_run_of_several_statements_is_offered_as_its_matching_one() {
        let pg = Engine::Postgres;
        let sql = "select * from ord;select id, total from orders";
        assert_eq!(super::matching_statement(sql, "select id", pg).as_deref(), Some("select id, total from orders"));
        assert_eq!(super::matching_statement(sql, "SELECT *", pg).as_deref(), Some("select * from ord"));
        assert_eq!(super::matching_statement(sql, "total", pg).as_deref(), Some("select id, total from orders"), "else the one that contains it");
        assert_eq!(super::matching_statement(sql, "customers", pg), None, "none matches: not offered");
        assert_eq!(super::matching_statement("select 'a;b'", "select", pg).as_deref(), Some("select 'a;b'"), "one statement stays whole");
    }

    #[test]
    fn nothing_is_suggested_right_after_a_semicolon() {
        let before = "select * from ord;";
        let start = super::statement_start(before, Engine::Postgres);
        assert!(before[start..].trim().is_empty());
        let before = "select ';' from t; sel";
        assert_eq!(&before[super::statement_start(before, Engine::Postgres)..], "sel");
    }

    #[test]
    fn the_footer_names_ctrl_r_as_the_platform_writes_it() {
        assert_eq!(super::footer_source(false), "Ctrl+R searches all your history");
        assert_eq!(super::footer_source(true), "⌃R searches all your history");
    }

    #[test]
    fn history_rows_say_when_they_last_ran() {
        use chrono::TimeZone as _;
        let now = chrono::Local.with_ymd_and_hms(2026, 12, 6, 20, 0, 0).unwrap();
        let at = |d, h| chrono::Local.with_ymd_and_hms(2026, 12, d, h, 5, 0).unwrap().with_timezone(&chrono::Utc);
        assert_eq!(api::when(at(6, 7), now), "07:05");
        assert_eq!(api::when(at(5, 7), now), "Yesterday");
        assert_eq!(api::when(at(1, 7), now), "Tue");
        assert_eq!(api::when(at(2, 7) - chrono::Duration::days(30), now), "2 Nov");
    }

    use super::*;

    #[test]
    fn file_paths_and_client_commands_keep_todays_completion() {
        assert_eq!(mode(Engine::Postgres, "\\i rep"), Mode::Classic);
        assert_eq!(mode(Engine::Postgres, "\\d"), Mode::Classic);
        assert_eq!(mode(Engine::Oracle, "@rep"), Mode::Classic);
        assert_eq!(mode(Engine::MySql, "source ~/a"), Mode::Classic);
        assert_eq!(mode(Engine::Postgres, "select * from ord"), Mode::Sql);
        assert_eq!(mode(Engine::Postgres, "select 1;\n\\i x"), Mode::Classic, "the line the caret is on");
    }

    #[test]
    fn history_matches_the_statement_at_the_caret() {
        assert_eq!(statement_start("select * from ord", Engine::Postgres), 0);
        assert_eq!(statement_start("  select 1", Engine::Postgres), 2);
        let two = "select 1;\nselect * from ord";
        assert_eq!(&two[statement_start(two, Engine::Postgres)..], "select * from ord");
        assert_eq!(statement_start("select 1; ", Engine::Postgres), "select 1; ".len(), "a fresh statement after ;");
    }

    #[test]
    fn often_used_tables_lead_the_words() {
        let w = |t: &str, k: &str| (t.to_string(), k.to_string(), 0..2);
        let rows = rank_words(vec![w("ORDER", "keyword"), w("orders", "table"), w("order_items", "table"), w("orders", "table")], &["orders".into()]);
        let shown: Vec<_> = rows.iter().map(|r| (r.text.as_str(), match &r.kind { RowKind::Word { kind } => kind.as_str(), _ => "" })).collect();
        assert_eq!(shown, vec![("orders", "table · often used"), ("ORDER", "keyword"), ("order_items", "table")]);
    }
}
