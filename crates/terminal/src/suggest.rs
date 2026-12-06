//! Suggestions at the terminal prompt (phase 13c, boards Terminal, Keys,
//! HintEdges; docs/PHASE13.md): the grey text after the caret and one list
//! of alternatives in two groups, Words and From your history.
//!
//! This is the model only: what is suggested and what each key does to it.
//! It holds no UI and no I/O, so the key table is tested on its own. The tab
//! feeds it the prompt's text and the sources' results, applies the
//! [`Effect`]s it returns to the prompt, and draws [`Suggest::grey`],
//! [`Suggest::rows`] and [`Suggest::hints`].
//!
//! The terminal's differences from the editor:
//! - The list opens upward, above the prompt, mirrored: the first row you
//!   reach is the grey text's, so row 0 (the lead group's first) sits at
//!   the bottom next to the prompt, then the rule, then the other group
//!   above it. ↑ chooses from row 0 on up, and ↓ walks back down to the
//!   caret. When the list doesn't fit above the prompt it opens below in
//!   the normal top-down order (row 0 first) and the keys follow what you
//!   see: ↓ chooses row 0 and on down, ↑ walks back ([`Suggest::set_below`]).
//! - Enter always runs what is typed: it never inserts a suggestion. A
//!   chosen row goes in with Tab, and hints never show Enter.

use std::ops::Range;

/// One row of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub kind: RowKind,
    /// What the row shows: a word, a continuation's inserted part, a query's SQL.
    pub label: String,
    /// The edit it makes: `text` replaces the prompt's `replace`.
    pub replace: Range<usize>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowKind {
    /// Words: a keyword, a table, a column, a client command, with its
    /// quiet kind word ("keyword", "table · often used").
    Word { kind: String },
    /// The rest of the clause or line from History. `typed`: the part of
    /// the line already typed, drawn dimmed before the inserted part.
    /// `time`: when it last ran ("07:12", "Yesterday").
    Continuation { typed: String, time: Option<String> },
    /// A whole recent query (phase 12's query row): it replaces the
    /// statement at the caret.
    Query { name: Option<String>, hits: Vec<usize>, time: Option<String> },
}

impl Row {
    pub fn group(&self) -> Group {
        match self.kind {
            RowKind::Word { .. } => Group::Words,
            _ => Group::History,
        }
    }
}

/// The list's two groups, split by one hairline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Words,
    History,
}

/// The grey text: Jnana's one best next step, after the caret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grey {
    /// The text after the caret.
    pub text: String,
    /// What Tab takes: the first word, leading space included (`0..end`).
    pub first_word: Range<usize>,
    /// A strong history continuation: its first word is drawn a step darker.
    pub strong: bool,
}

impl Grey {
    pub fn new(text: String, strong: bool) -> Option<Self> {
        if text.is_empty() {
            return None;
        }
        let first_word = 0..first_word_end(&text);
        Some(Self { text, first_word, strong })
    }

    /// The grey text is more than one word (a clause or a line).
    pub fn is_clause(&self) -> bool {
        !self.text[self.first_word.end..].trim().is_empty()
    }
}

/// Where Tab stops in `text`: past leading spaces, then one word (letters,
/// digits, `_`), or one other character (`(`, `=`, `'`).
pub fn first_word_end(text: &str) -> usize {
    let lead = text.len() - text.trim_start().len();
    let rest = &text[lead..];
    let word: usize = rest.chars().take_while(|c| is_word(*c)).map(char::len_utf8).sum();
    let len = if word > 0 { word } else { rest.chars().next().map_or(0, char::len_utf8) };
    lead + len
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$' | '#')
}

/// A key the prompt hands to the suggestions first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Tab,
    /// → with the caret at the end of its line.
    RightAtEnd,
    /// ⌘→ (Ctrl+→ on Windows and Linux).
    TakeAll,
    Up,
    Down,
    Escape,
    /// ↵: runs the input in the terminal, whatever is suggested.
    Enter,
    /// Ctrl+Space (⌥Esc on a Mac): open the list now.
    Open,
}

/// What the prompt does after a key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Not the suggestions' key now: it does what it does today.
    Pass,
    /// Handled; the prompt's text stays as it is.
    Handled,
    /// Insert this at the caret.
    Insert(String),
    /// Replace the prompt's `range` with `text`, caret at its end.
    Replace { range: Range<usize>, text: String },
    /// Fetch suggestions now, even before a word (Ctrl+Space).
    Fetch,
}

/// A key hint in the grey text (variant C: keys at their stops).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hint {
    /// Where it sits: a byte offset into the shown grey text.
    pub at: usize,
    pub key: HintKey,
    /// "insert" with a row chosen.
    pub label: Option<&'static str>,
    /// Used ten times: drawn as a hairline mark at the same stop, not a
    /// keycap (hint shortening).
    pub shortened: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HintKey {
    Tab,
    /// ⌘→ / Ctrl+→: takes all of it.
    TakeAll,
}

/// The sources' results for one text and caret.
#[derive(Debug, Clone, Default)]
pub struct Found {
    /// Words, best first (often used tables already first).
    pub words: Vec<Row>,
    pub continuations: Vec<Cont>,
    pub recent: Vec<Recent>,
    /// Where the statement at the caret starts: a chosen whole query
    /// replaces it, from here to `statement_end`.
    pub statement_start: usize,
    /// Where it ends (before its `;`): the separator and any statements
    /// after it stay. `None`: the end of the prompt.
    pub statement_end: Option<usize>,
}

/// A history continuation (`jnana_db::suggest::Continuation`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cont {
    pub insert: String,
    pub strong: bool,
    /// When it last ran, as the row shows it.
    pub time: Option<String>,
}

/// A recent query (`jnana_db::suggest::RecentQuery`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recent {
    pub sql: String,
    pub name: Option<String>,
    pub hits: Vec<usize>,
    pub time: Option<String>,
}

/// Preferences › Editor's suggestion switches as the prompt reads them
/// (`SuggestPrefs`; `terminal` off means no suggestions at the prompt, so
/// the tab never builds them).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Switches {
    pub grey: bool,
    pub words: bool,
    pub history: bool,
    pub key_hints: bool,
}

impl Default for Switches {
    fn default() -> Self {
        Self { grey: true, words: true, history: true, key_hints: true }
    }
}

/// Where the list opens: above the prompt (it fits between the prompt and
/// the top of the transcript), or below it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListDirection {
    Up,
    Down,
}

/// The keys the list's footer shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FooterKeys {
    /// Tab One word, → All of it, ↑ Choose (the list above the prompt).
    Terminal,
    /// Tab One word, → All of it, ↓ Choose (the list below the prompt).
    TerminalBelow,
    /// A word or a continuation chosen: Tab Insert, Esc Hide.
    Insert,
    /// A whole query chosen: Tab Replace, Esc Hide.
    Replace,
    /// Grey text off (nothing for Tab or → to take): ↑ Choose, Esc Hide.
    ChooseUp,
    /// The same with the list below the prompt: ↓ Choose, Esc Hide.
    ChooseDown,
}

/// Rows of each group the list shows at most.
pub const MAX_WORDS: usize = 4;
pub const MAX_CONTINUATIONS: usize = 3;
pub const MAX_RECENT: usize = 3;

/// The prompt's suggestions now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Suggest {
    grey: Option<Grey>,
    /// The list's rows, row 0 first: the row next to the prompt (drawn at
    /// the bottom of the upward list), the lead group, then the other.
    rows: Vec<Row>,
    /// The list shows (Esc hides it; typing or Ctrl+Space shows it again).
    open: bool,
    /// The row chosen with ↑; `None` until then.
    chosen: Option<usize>,
    /// The text and caret these are for.
    text: String,
    caret: usize,
    /// Key hints show (Preferences › Show keys next to suggestions).
    key_hints: bool,
    /// Tab's and take-all's hints are shortened to marks.
    shortened: (bool, bool),
    /// The list opens below the prompt (no room above): ↓ goes into it.
    below: bool,
    /// Preferences › Show the top suggestion in grey: off, nothing is
    /// drawn after the caret, not even a chosen row's preview.
    grey_on: bool,
}

impl Suggest {
    /// Suggestions for `text` with the caret at `caret`, from `found`.
    /// Grey text shows only with the caret at the end of its line.
    pub fn build(text: &str, caret: usize, found: Found) -> Self {
        Self::build_with(text, caret, found, Switches::default())
    }

    /// [`Self::build`] with Preferences' switches: Words or history left
    /// out, no grey text, no key hints.
    pub fn build_with(text: &str, caret: usize, mut found: Found, on: Switches) -> Self {
        if !on.words {
            // The client's own commands (`delimiter`, `\\i`…) aren't SQL
            // Words: they stay with Words off, as the classic menu had them.
            found.words.retain(|w| matches!(&w.kind, RowKind::Word { kind } if kind == "command"));
        }
        if !on.history {
            found.continuations.clear();
            found.recent.clear();
        }
        // The strong continuation (the grey clause) leads its group.
        if let Some(i) = found.continuations.iter().position(|c| c.strong && !c.insert.is_empty()) {
            let c = found.continuations.remove(i);
            found.continuations.insert(0, c);
        }
        let caret = caret.min(text.len());
        let before = &text[..caret];
        let line_start = before.rfind('\n').map_or(0, |i| i + 1);
        // The row's typed part: only the statement at the caret (after the
        // last top-level `;`), on its current line.
        let statement_start = found.statement_start.min(caret);
        let typed_line = &before[line_start.max(statement_start)..];
        let at_line_end = text[caret..].split('\n').next().is_none_or(|rest| rest.trim().is_empty());
        let word_start = before.char_indices().rev().take_while(|(_, c)| is_word(*c)).last().map_or(caret, |(i, _)| i);
        let typed_word = &before[word_start..];
        let mid_word = !typed_word.is_empty();

        let mut words: Vec<Row> = found.words.into_iter().take(MAX_WORDS).collect();
        // Mid-word, a continuation's first part finishes the typed word: in
        // the typed case, as a word would be (`CUST` → `CUSTOMERS_BY_…`).
        for c in &mut found.continuations {
            c.insert = in_typed_case(typed_word, &c.insert);
        }
        // A continuation that only finishes a listed word adds nothing.
        found.continuations.retain(|c| {
            !c.insert.trim().is_empty() && !words.iter().any(|w| rest_of_word(typed_word, &w.text).is_some_and(|r| r.eq_ignore_ascii_case(c.insert.trim_end())))
        });
        let mut history: Vec<Row> = found
            .continuations
            .iter()
            .take(MAX_CONTINUATIONS)
            .map(|c| Row { kind: RowKind::Continuation { typed: typed_line.to_string(), time: c.time.clone() }, label: c.insert.clone(), replace: caret..caret, text: c.insert.clone() })
            .collect();
        history.extend(found.recent.into_iter().take(MAX_RECENT).map(|r| Row {
            kind: RowKind::Query { name: r.name, hits: r.hits, time: r.time },
            label: r.sql.clone(),
            replace: statement_start..found.statement_end.unwrap_or(text.len()).clamp(caret, text.len()),
            text: r.sql,
        }));

        // The grey text (as the editor's, crates/query/src/suggest.rs):
        // mid-word, Words lead and the grey text is the word's rest, even
        // over a strong continuation; else a strong continuation's clause;
        // else (after a space) the next word of the best continuation.
        let strong = found.continuations.first().filter(|c| c.strong && !c.insert.is_empty());
        let word_rest = words.iter().find_map(|w| rest_of_word(typed_word, &w.text)).filter(|_| mid_word);
        let (grey, lead) = if !at_line_end {
            (None, if mid_word { Group::Words } else { Group::History })
        } else if let Some(rest) = word_rest {
            (Grey::new(rest, false), Group::Words)
        } else if let Some(c) = strong {
            (Grey::new(c.insert.clone(), true), Group::History)
        } else if mid_word {
            (None, if words.is_empty() && !history.is_empty() { Group::History } else { Group::Words })
        } else {
            let next = found.continuations.first().map(|c| c.insert[..first_word_end(&c.insert)].to_string());
            (next.and_then(|n| Grey::new(n, false)), Group::History)
        };
        // The top row is always the grey text's.
        if let (Some(g), Group::Words) = (&grey, lead)
            && let Some(i) = words.iter().position(|w| rest_of_word(typed_word, &w.text).as_deref() == Some(g.text.as_str()))
        {
            let w = words.remove(i);
            words.insert(0, w);
        }
        let rows: Vec<Row> = match lead {
            Group::Words => words.into_iter().chain(history).collect(),
            Group::History => history.into_iter().chain(words).collect(),
        };
        let grey = grey.filter(|_| on.grey);
        Self { open: !rows.is_empty(), grey, rows, chosen: None, text: text.to_string(), caret, key_hints: on.key_hints, shortened: (false, false), below: false, grey_on: on.grey }
    }

    /// Nothing suggested.
    pub fn none() -> Self {
        Self { key_hints: true, ..Self::default() }
    }

    pub fn is_empty(&self) -> bool {
        self.grey.is_none() && self.rows.is_empty()
    }

    /// The grey text as drawn: the chosen row's, else Jnana's own.
    pub fn grey(&self) -> Option<Grey> {
        if !self.grey_on {
            return None;
        }
        match self.chosen.and_then(|i| self.rows.get(i)) {
            Some(row) => {
                let shown = match &row.kind {
                    // A word or a continuation: what it adds after the caret.
                    RowKind::Word { .. } | RowKind::Continuation { .. } => self.added_by(row)?,
                    // A whole query replaces the prompt: drawn in the list
                    // (with the prompt struck through), not after the caret.
                    RowKind::Query { .. } => return None,
                };
                Grey::new(shown, false)
            }
            None => self.grey.clone(),
        }
    }

    /// What `row` adds after the caret (for a word: the rest of the word).
    fn added_by(&self, row: &Row) -> Option<String> {
        let before = &self.text[row.replace.start.min(self.text.len())..self.caret.min(self.text.len())];
        if before.is_empty() {
            return Some(row.text.clone());
        }
        rest_of_word(before, &row.text)
    }

    /// The list's rows while it shows, row 0 (next to the prompt, drawn at
    /// the bottom) first.
    pub fn rows(&self) -> &[Row] {
        if self.open { &self.rows } else { &[] }
    }

    pub fn is_open(&self) -> bool {
        self.open && !self.rows.is_empty()
    }

    pub fn chosen(&self) -> Option<usize> {
        self.chosen
    }

    /// Where the hairline goes: the index of the first row of the second group.
    pub fn split(&self) -> Option<usize> {
        let rows = self.rows();
        let first = rows.first()?.group();
        rows.iter().position(|r| r.group() != first)
    }

    /// Chooses row `i` (a click on it).
    pub fn choose(&mut self, i: usize) {
        if i < self.rows.len() && self.open {
            self.chosen = Some(i);
        }
    }

    /// The prompt's range a chosen whole query would replace (struck
    /// through while it is chosen).
    pub fn replaces(&self) -> Option<Range<usize>> {
        let row = self.chosen.and_then(|i| self.rows().get(i))?;
        matches!(row.kind, RowKind::Query { .. }).then(|| row.replace.clone())
    }

    /// Whether the grey text is a strong history line (first word darker).
    pub fn is_strong(&self) -> bool {
        self.chosen.is_none() && self.grey.as_ref().is_some_and(|g| g.strong)
    }

    /// Whether these suggestions are for this text and caret. The caret
    /// can move with no change to the text (← →, a click): then they are
    /// stale, and no key may take them.
    pub fn is_for(&self, text: &str, caret: usize) -> bool {
        self.text == text && self.caret == caret
    }

    /// The prompt text and caret these suggestions are for.
    pub fn typed_text(&self) -> (&str, usize) {
        (&self.text, self.caret)
    }

    /// Hint shortening: after ten uses a key's keycap becomes a mark.
    pub fn set_shortened(&mut self, tab: bool, take_all: bool) {
        self.shortened = (tab, take_all);
    }

    /// Where the list opens, as last drawn: below the prompt (no room
    /// above it), or above. ↑ and ↓ follow: the first key toward the list
    /// chooses row 0.
    pub fn set_below(&mut self, below: bool) {
        self.below = below;
    }

    pub fn is_below(&self) -> bool {
        self.below
    }

    /// The footer's keys for the list drawn `below` the prompt or above it.
    pub fn footer_keys(&self, below: bool) -> FooterKeys {
        match (self.chosen.is_some(), self.replaces().is_some(), below) {
            (true, true, _) => FooterKeys::Replace,
            (true, false, _) => FooterKeys::Insert,
            (false, _, true) if !self.grey_on => FooterKeys::ChooseDown,
            (false, _, false) if !self.grey_on => FooterKeys::ChooseUp,
            (false, _, true) => FooterKeys::TerminalBelow,
            (false, _, false) => FooterKeys::Terminal,
        }
    }

    /// The keys drawn in the grey text: never Enter in the terminal.
    pub fn hints(&self) -> Vec<Hint> {
        // A chosen whole query: Tab replaces the struck-through statement.
        if self.key_hints && self.replaces().is_some() {
            return vec![Hint { at: 0, key: HintKey::Tab, label: Some("replaces"), shortened: false }];
        }
        let Some(g) = self.grey().filter(|_| self.key_hints) else { return Vec::new() };
        if self.chosen.is_some() {
            // Says what Tab does to the chosen row: never shortened.
            return vec![Hint { at: g.text.len(), key: HintKey::Tab, label: Some("insert"), shortened: false }];
        }
        let mut out = vec![Hint { at: g.first_word.end, key: HintKey::Tab, label: None, shortened: self.shortened.0 }];
        if g.is_clause() {
            out.push(Hint { at: g.text.len(), key: HintKey::TakeAll, label: None, shortened: self.shortened.1 });
        }
        out
    }

    /// What `key` does now (the terminal's key table).
    pub fn key(&mut self, key: Key) -> Effect {
        // Below the prompt the list is entered with ↓ and left with ↑: the
        // table is written for the upward list, so the arrows swap.
        let key = match (self.below, key) {
            (true, Key::Up) => Key::Down,
            (true, Key::Down) => Key::Up,
            (_, key) => key,
        };
        match key {
            Key::Tab => match self.chosen.and_then(|i| self.rows.get(i)).cloned() {
                Some(row) => {
                    *self = Self::none();
                    Effect::Replace { range: row.replace, text: row.text }
                }
                None => match &self.grey {
                    // One word of the grey text; typing through keeps the rest.
                    Some(g) => Effect::Insert(g.text[..g.first_word.end].to_string()),
                    // No grey text: open the list (the terminal's Tab never indents).
                    None => Effect::Fetch,
                },
            },
            Key::RightAtEnd | Key::TakeAll => {
                if self.chosen.is_some() {
                    // Moves the caret; the list closes.
                    self.chosen = None;
                    self.open = false;
                    return Effect::Pass;
                }
                match self.grey.take() {
                    Some(g) => {
                        *self = Self::none();
                        Effect::Insert(g.text)
                    }
                    None => Effect::Pass,
                }
            }
            // The list sits above the prompt, mirrored: ↑ goes into it at
            // row 0 (the grey text's, nearest the caret) and on up,
            // stopping at the top.
            Key::Up if self.is_open() => {
                let last = self.rows.len() - 1;
                self.chosen = Some(self.chosen.map_or(0, |i| (i + 1).min(last)));
                Effect::Handled
            }
            Key::Up => Effect::Pass,
            // ↓ walks back down; past row 0 the caret is back.
            Key::Down => match self.chosen {
                Some(0) => {
                    self.chosen = None;
                    Effect::Handled
                }
                Some(i) => {
                    self.chosen = Some(i - 1);
                    Effect::Handled
                }
                None => Effect::Pass,
            },
            Key::Escape => {
                if self.chosen.take().is_some() {
                    Effect::Handled
                } else if self.is_open() {
                    self.open = false;
                    Effect::Handled
                } else if self.grey.take().is_some() {
                    Effect::Handled
                } else {
                    Effect::Pass
                }
            }
            // Enter runs what is typed; the suggestions go.
            Key::Enter => {
                *self = Self::none();
                Effect::Pass
            }
            Key::Open if self.chosen.is_some() => Effect::Handled,
            Key::Open => {
                self.open = true;
                Effect::Fetch
            }
        }
    }

    /// The prompt's text changed to `text`, caret at `caret`. Typing that
    /// matches the grey text keeps it (shorter) and narrows the list, with
    /// no row chosen; anything else hides both until the next pause (the
    /// tab then fetches afresh). Whether the suggestions survived.
    pub fn typed(&mut self, text: &str, caret: usize) -> bool {
        let inserted = (caret >= self.caret && text.len() == self.text.len() + (caret - self.caret))
            .then(|| (text.get(..self.caret), text.get(self.caret..caret), text.get(caret..)))
            .and_then(|(a, b, c)| Some((a?, b?, c?)))
            .filter(|(a, _, c)| *a == &self.text[..self.caret] && *c == &self.text[self.caret..])
            .map(|(_, b, _)| b.to_string());
        let kept = match (&inserted, &self.grey) {
            (Some(s), Some(g)) if !s.is_empty() && g.text.len() > s.len() && g.text.get(..s.len()).is_some_and(|p| p.eq_ignore_ascii_case(s)) => {
                Grey::new(g.text[s.len()..].to_string(), g.strong)
            }
            _ => None,
        };
        let Some(grey) = kept else {
            *self = Self::none();
            return false;
        };
        let typed = inserted.unwrap_or_default();
        let old_caret = self.caret;
        // Narrow: rows that still extend what is typed.
        let rows: Vec<Row> = std::mem::take(&mut self.rows)
            .into_iter()
            .filter_map(|mut r| match r.kind {
                RowKind::Continuation { .. } => {
                    let rest = r.text.get(..typed.len()).filter(|p| p.eq_ignore_ascii_case(&typed)).map(|_| r.text[typed.len()..].to_string())?;
                    if let RowKind::Continuation { typed: t, .. } = &mut r.kind {
                        t.push_str(&typed);
                    }
                    r.label = rest.clone();
                    r.text = rest;
                    r.replace = caret..caret;
                    (!r.text.is_empty()).then_some(r)
                }
                RowKind::Word { .. } => {
                    let before = format!("{}{typed}", &self.text[r.replace.start.min(old_caret)..old_caret]);
                    let fits = r.text.len() > before.len() && r.text.get(..before.len()).is_some_and(|p| p.eq_ignore_ascii_case(&before));
                    // It now replaces through what was just typed.
                    r.replace = r.replace.start..caret;
                    fits.then_some(r)
                }
                RowKind::Query { .. } => {
                    // The statement grew by what was typed at the caret.
                    r.replace = r.replace.start..(r.replace.end + typed.len()).min(text.len());
                    Some(r)
                }
            })
            .collect();
        self.rows = rows;
        self.grey = Some(grey);
        self.chosen = None;
        self.text = text.to_string();
        self.caret = caret;
        true
    }
}

/// The rest of `word` after `typed`, when `word` starts with it (any case),
/// in the case the user types: a keyword typed in lower case goes on in
/// lower case.
pub fn rest_of_word(typed: &str, word: &str) -> Option<String> {
    let head = word.get(..typed.len())?;
    if !head.eq_ignore_ascii_case(typed) || word.len() == typed.len() {
        return None;
    }
    let rest = &word[typed.len()..];
    let lower = typed.chars().any(|c| c.is_alphabetic()) && typed.chars().all(|c| !c.is_uppercase());
    let upper = typed.chars().any(|c| c.is_alphabetic()) && typed.chars().all(|c| !c.is_lowercase());
    let is_keyword_like = word.chars().all(|c| !c.is_lowercase());
    Some(if is_keyword_like && lower {
        rest.to_lowercase()
    } else if upper && word.chars().all(|c| !c.is_uppercase()) {
        rest.to_uppercase()
    } else {
        rest.to_string()
    })
}

/// `insert` with its first part (the rest of the word `typed` is in) in
/// the typed case, as [`rest_of_word`] gives a word; the rest of the clause
/// stays as History wrote it. A quoted name keeps its case.
pub fn in_typed_case(typed: &str, insert: &str) -> String {
    let end = insert.char_indices().find(|(_, c)| !is_word(*c)).map_or(insert.len(), |(i, _)| i);
    if typed.is_empty() || end == 0 {
        return insert.to_string();
    }
    let (head, tail) = insert.split_at(end);
    let letters = typed.chars().any(char::is_alphabetic);
    let head = if letters && typed.chars().all(|c| !c.is_uppercase()) && head.chars().all(|c| !c.is_lowercase()) {
        // Lower-case typing folds an upper-case name or keyword.
        head.to_lowercase()
    } else if letters && typed.chars().all(|c| !c.is_lowercase()) && head.chars().all(|c| !c.is_uppercase()) {
        // Upper-case typing (Oracle's habit) raises a lower-case one.
        head.to_uppercase()
    } else {
        head.to_string()
    };
    format!("{head}{tail}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str, kind: &str, replace: Range<usize>) -> Row {
        Row { kind: RowKind::Word { kind: kind.into() }, label: text.into(), replace, text: text.into() }
    }

    fn cont(insert: &str, strong: bool) -> Cont {
        Cont { insert: insert.into(), strong, time: None }
    }

    fn recent(sql: &str) -> Recent {
        Recent { sql: sql.into(), name: Some("Paid orders".into()), hits: vec![], time: None }
    }

    /// "select * from orders where sta|" with a word and history.
    fn mid_word() -> Suggest {
        let text = "select * from orders where sta";
        let found = Found {
            words: vec![word("status", "column", 27..30), word("start_date", "column", 27..30)],
            continuations: vec![],
            recent: vec![recent("select * from orders where status = 'paid'")],
            statement_start: 0,
            statement_end: None,
        };
        Suggest::build(text, text.len(), found)
    }

    /// "select * from orders where |" with a strong continuation.
    fn clause() -> Suggest {
        let text = "select * from orders where ";
        let found = Found {
            words: vec![],
            continuations: vec![cont("status = 'paid' and placed_at >= now()", true), cont("id = 4410", false)],
            recent: vec![recent("select * from orders where status = 'paid'")],
            statement_start: 0,
            statement_end: None,
        };
        Suggest::build(text, text.len(), found)
    }

    #[test]
    fn the_grey_text_is_the_rest_of_the_word_mid_word_and_its_row_leads() {
        let s = mid_word();
        let g = s.grey().unwrap();
        assert_eq!(g.text, "tus");
        assert!(!g.is_clause());
        assert_eq!(s.rows()[0].text, "status", "the top row is the grey text's");
        assert_eq!(s.rows()[0].group(), Group::Words, "mid-word, Words lead");
        assert_eq!(s.split(), Some(2), "one hairline between the groups");
        assert_eq!(s.chosen(), None, "nothing chosen until ↑");
        assert_eq!(s.hints(), vec![Hint { at: 3, key: HintKey::Tab, label: None, shortened: false }], "one word: only Tab");
    }

    #[test]
    fn a_strong_continuation_is_the_grey_clause_and_history_leads() {
        let s = clause();
        let g = s.grey().unwrap();
        assert!(g.strong && g.is_clause());
        assert_eq!(&g.text[g.first_word.clone()], "status");
        assert_eq!(s.rows()[0].group(), Group::History);
        assert_eq!(s.rows()[0].text, g.text);
        // A clause: Tab after the first word, ⌘→ at the end, never Enter.
        assert_eq!(s.hints(), vec![Hint { at: 6, key: HintKey::Tab, label: None, shortened: false }, Hint { at: g.text.len(), key: HintKey::TakeAll, label: None, shortened: false }]);
    }

    #[test]
    fn after_a_space_the_grey_text_is_the_next_word_of_the_best_line() {
        let text = "select * from orders where ";
        let s = Suggest::build(text, text.len(), Found { continuations: vec![cont("status = 'paid'", false)], ..Found::default() });
        assert_eq!(s.grey().unwrap().text, "status");
        assert_eq!(s.rows().len(), 1);
    }

    #[test]
    fn no_grey_text_before_the_end_of_the_line_and_no_empty_list() {
        let text = "select sta from orders";
        let s = Suggest::build(text, 10, Found { words: vec![word("status", "column", 7..10)], ..Found::default() });
        assert!(s.grey().is_none());
        assert_eq!(s.rows().len(), 1);
        let none = Suggest::build("select ", 7, Found::default());
        assert!(none.is_empty() && !none.is_open(), "never an empty list");
    }

    #[test]
    fn tab_takes_one_word_then_typing_through_keeps_the_rest() {
        let mut s = clause();
        let text = "select * from orders where ";
        assert_eq!(s.key(Key::Tab), Effect::Insert("status".into()));
        // The prompt inserts it: the same as typing it.
        let now = format!("{text}status");
        assert!(s.typed(&now, now.len()));
        let g = s.grey().unwrap();
        assert_eq!(g.text, " = 'paid' and placed_at >= now()");
        assert_eq!(&g.text[g.first_word.clone()], " =", "the next Tab takes the next stop");
        assert_eq!(s.rows()[0].text, g.text, "the continuation narrowed with it");
    }

    #[test]
    fn right_at_the_end_or_take_all_takes_all_of_it() {
        for key in [Key::RightAtEnd, Key::TakeAll] {
            let mut s = clause();
            assert_eq!(s.key(key), Effect::Insert("status = 'paid' and placed_at >= now()".into()));
            assert!(s.is_empty());
        }
        let mut none = Suggest::none();
        assert_eq!(none.key(Key::RightAtEnd), Effect::Pass, "with no grey text, → works as today");
    }

    #[test]
    fn up_chooses_from_the_upward_list_and_down_gives_the_caret_back() {
        let mut s = mid_word();
        assert_eq!(s.key(Key::Up), Effect::Handled);
        assert_eq!(s.chosen(), Some(0), "row 0 first: the grey text's, at the bottom next to the caret");
        assert_eq!(s.grey().unwrap().text, "tus", "one ↑ chooses what the grey text shows");
        assert_eq!(s.key(Key::Up), Effect::Handled);
        assert_eq!(s.key(Key::Up), Effect::Handled);
        assert_eq!(s.key(Key::Up), Effect::Handled);
        assert_eq!(s.chosen(), Some(2), "stops at the top row");
        assert_eq!(s.key(Key::Down), Effect::Handled);
        assert_eq!(s.key(Key::Down), Effect::Handled);
        assert_eq!(s.key(Key::Down), Effect::Handled);
        assert_eq!(s.chosen(), None, "↓ past row 0 gives the caret back");
        assert_eq!(s.key(Key::Down), Effect::Pass, "then ↓ is the prompt's own");
        // No list: ↑ is this tab's recall, as today.
        assert_eq!(Suggest::none().key(Key::Up), Effect::Pass);
    }

    #[test]
    fn the_footer_names_the_keys_for_where_the_list_is_and_what_is_chosen() {
        let mut s = mid_word();
        assert_eq!(s.footer_keys(false), FooterKeys::Terminal);
        assert_eq!(s.footer_keys(true), FooterKeys::TerminalBelow);
        s.key(Key::Up);
        assert_eq!(s.footer_keys(false), FooterKeys::Insert);
        s.key(Key::Up);
        s.key(Key::Up);
        assert_eq!(s.footer_keys(true), FooterKeys::Replace, "a whole query: Tab Replace");
        // Grey text off: nothing for Tab or → to take, so only Choose.
        let text = "select * from orders where sta";
        let found = Found { words: vec![word("status", "column", 27..30)], ..Found::default() };
        let off = Suggest::build_with(text, text.len(), found, Switches { grey: false, ..Switches::default() });
        assert_eq!(off.footer_keys(false), FooterKeys::ChooseUp);
        assert_eq!(off.footer_keys(true), FooterKeys::ChooseDown);
    }

    #[test]
    fn mid_word_words_lead_and_the_word_is_grey_even_over_a_strong_continuation() {
        // QA qa2-39s: Oracle `SELECT * FROM CUST`, the often used table and a
        // strong history line for a view.
        let text = "SELECT * FROM CUST";
        let found = Found {
            words: vec![word("CUSTOMERS", "table · often used", 14..18), word("CUSTOMERS_BY_COUNTRY", "view", 14..18)],
            continuations: vec![cont("omers_by_country", true)],
            recent: vec![recent("select * from customers_by_country")],
            statement_start: 0,
            statement_end: None,
        };
        let s = Suggest::build(text, text.len(), found);
        assert_eq!(s.grey().unwrap().text, "OMERS", "the often used table's rest, in the typed case");
        assert!(!s.is_strong());
        assert_eq!(s.rows()[0].group(), Group::Words, "mid-word, Words lead");
        assert_eq!(s.rows()[0].text, "CUSTOMERS", "the grey text is the top row");
        // ↑ (or ↓ below) chooses what the grey text shows.
        let mut s = s;
        s.key(Key::Up);
        assert_eq!(s.grey().unwrap().text, "OMERS");
    }

    #[test]
    fn mid_word_a_continuation_follows_the_typed_case_and_matches_its_row() {
        assert_eq!(in_typed_case("CUST", "omers_by_country where x = 1"), "OMERS_BY_COUNTRY where x = 1");
        assert_eq!(in_typed_case("cust", "OMERS where"), "omers where", "lower typing folds an upper-case name");
        assert_eq!(in_typed_case("Cust", "omers"), "omers");
        assert_eq!(in_typed_case("", "status = 1"), "status = 1", "after a space: as History wrote it");
        assert_eq!(in_typed_case("CUST", " = 1"), " = 1");
        // With no word for it, the continuation is the grey text and its row
        // says the same.
        let text = "SELECT * FROM CUST";
        let found = Found { continuations: vec![cont("omers_by_country", true)], statement_start: 0, ..Found::default() };
        let s = Suggest::build(text, text.len(), found);
        assert_eq!(s.grey().unwrap().text, "OMERS_BY_COUNTRY");
        assert_eq!(s.rows()[0].label, "OMERS_BY_COUNTRY", "the row matches the grey text");
        // A continuation that only finishes a listed word adds nothing.
        let found = Found { words: vec![word("CUSTOMERS", "table", 14..18)], continuations: vec![cont("omers", true)], statement_start: 0, ..Found::default() };
        let s = Suggest::build(text, text.len(), found);
        assert_eq!(s.rows().len(), 1);
    }

    #[test]
    fn a_chosen_query_replaces_only_the_statement_at_the_caret() {
        // CodeRabbit 4819368322: `select 9;` after it stays.
        let text = "select 1;\nselect 9;";
        let found = Found { recent: vec![recent("select 1 + 1")], statement_start: 0, statement_end: Some(8), ..Found::default() };
        let mut s = Suggest::build(text, 8, found);
        s.key(Key::Up);
        assert_eq!(s.replaces(), Some(0..8), "the strike covers the same range");
        assert_eq!(s.key(Key::Tab), Effect::Replace { range: 0..8, text: "select 1 + 1".into() });
    }

    #[test]
    fn keys_never_take_suggestions_made_for_another_caret() {
        let s = mid_word();
        let text = "select * from orders where sta";
        assert!(s.is_for(text, text.len()));
        assert!(!s.is_for(text, text.len() - 1), "the caret moved: stale");
    }

    #[test]
    fn a_word_typed_through_replaces_through_the_new_letter() {
        // CodeRabbit: `sel` → SELECT, type `e`, choose it: `SELECT`, not `SELECTe`.
        let found = Found { words: vec![word("SELECT", "keyword", 0..3), word("SELF", "keyword", 0..3)], ..Found::default() };
        let mut s = Suggest::build("sel", 3, found);
        assert!(s.typed("sele", 4));
        s.key(Key::Up);
        assert_eq!(s.key(Key::Tab), Effect::Replace { range: 0..4, text: "SELECT".into() });
    }

    #[test]
    fn with_grey_off_a_chosen_row_shows_nothing_after_the_caret() {
        let text = "select * from orders where sta";
        let found = Found { words: vec![word("status", "column", 27..30)], ..Found::default() };
        let mut s = Suggest::build_with(text, text.len(), found, Switches { grey: false, ..Switches::default() });
        s.key(Key::Up);
        assert_eq!(s.chosen(), Some(0));
        assert_eq!(s.grey(), None);
        assert!(s.hints().is_empty());
        assert_eq!(s.key(Key::Tab), Effect::Replace { range: 27..30, text: "status".into() }, "Tab still inserts it");
    }

    #[test]
    fn client_commands_stay_with_words_off() {
        let found = Found { words: vec![word("delimiter", "command", 0..4), word("delete", "keyword", 0..4)], ..Found::default() };
        let s = Suggest::build_with("deli", 4, found, Switches { words: false, ..Switches::default() });
        assert_eq!(s.rows().iter().map(|r| r.text.as_str()).collect::<Vec<_>>(), vec!["delimiter"]);
    }

    #[test]
    fn rows_show_only_the_statement_being_typed() {
        let text = "select * from ord; select id, ";
        let found = Found { continuations: vec![cont("total from orders", false)], statement_start: 19, ..Found::default() };
        let s = Suggest::build(text, text.len(), found);
        assert_eq!(s.rows()[0].kind, RowKind::Continuation { typed: "select id, ".into(), time: None }, "never the statement before the ;");
    }

    #[test]
    fn below_the_prompt_the_arrows_follow_the_list() {
        let mut s = mid_word();
        s.set_below(true);
        assert_eq!(s.key(Key::Up), Effect::Pass, "↑ is the prompt's own: the list is below");
        assert_eq!(s.key(Key::Down), Effect::Handled);
        assert_eq!(s.chosen(), Some(0), "↓ chooses row 0, the grey text's, at the top next to the prompt");
        assert_eq!(s.key(Key::Down), Effect::Handled);
        assert_eq!(s.key(Key::Down), Effect::Handled);
        assert_eq!(s.key(Key::Down), Effect::Handled);
        assert_eq!(s.chosen(), Some(2), "stops at the bottom row");
        assert_eq!(s.key(Key::Up), Effect::Handled);
        assert_eq!(s.key(Key::Up), Effect::Handled);
        assert_eq!(s.key(Key::Up), Effect::Handled);
        assert_eq!(s.chosen(), None, "↑ past row 0 gives the caret back");
        assert_eq!(s.key(Key::Up), Effect::Pass);
        // No list: ↓ is the prompt's own, as today.
        let mut none = Suggest::none();
        none.set_below(true);
        assert_eq!(none.key(Key::Down), Effect::Pass);
    }

    #[test]
    fn a_chosen_row_goes_in_with_tab_and_enter_still_runs() {
        let mut s = mid_word();
        s.key(Key::Up);
        s.key(Key::Up);
        // The grey text becomes the row; the hint says Tab insert, never Enter.
        assert_eq!(s.grey().unwrap().text, "rt_date");
        assert_eq!(s.hints(), vec![Hint { at: 7, key: HintKey::Tab, label: Some("insert"), shortened: false }]);
        assert_eq!(s.key(Key::Tab), Effect::Replace { range: 27..30, text: "start_date".into() });
        assert!(s.is_empty());
        // Enter runs what is typed, whatever is chosen.
        let mut s = mid_word();
        s.key(Key::Up);
        assert_eq!(s.key(Key::Enter), Effect::Pass);
        assert!(s.is_empty());
    }

    #[test]
    fn a_chosen_query_replaces_the_prompt_with_tab() {
        let mut s = mid_word();
        s.key(Key::Up);
        assert_eq!(s.replaces(), None, "a word replaces nothing");
        s.key(Key::Up);
        s.key(Key::Up);
        assert!(matches!(s.rows()[2].kind, RowKind::Query { .. }));
        assert_eq!(s.grey(), None, "a whole query is drawn in the list, not after the caret");
        let text_len = "select * from orders where sta".len();
        assert_eq!(s.replaces(), Some(0..text_len), "the statement it replaces is struck through");
        assert_eq!(s.hints(), vec![Hint { at: 0, key: HintKey::Tab, label: Some("replaces"), shortened: false }], "Tab replaces, never Enter");
        assert_eq!(s.key(Key::Tab), Effect::Replace { range: 0..text_len, text: "select * from orders where status = 'paid'".into() });
        // After an earlier statement, only the statement at the caret is replaced.
        let text = "select 1; select * from orders where sta";
        let found = Found { words: vec![word("status", "column", 37..40)], recent: vec![recent("select * from orders where status = 'paid'")], statement_start: 10, ..Found::default() };
        let mut s = Suggest::build(text, text.len(), found);
        s.key(Key::Up);
        s.key(Key::Up);
        assert_eq!(s.key(Key::Tab), Effect::Replace { range: 10..text.len(), text: "select * from orders where status = 'paid'".into() });
    }

    #[test]
    fn esc_unchooses_then_hides_the_list_then_clears_the_grey_text() {
        let mut s = mid_word();
        s.key(Key::Up);
        assert_eq!(s.key(Key::Escape), Effect::Handled);
        assert_eq!((s.chosen(), s.is_open()), (None, true));
        assert_eq!(s.key(Key::Escape), Effect::Handled);
        assert!(!s.is_open() && s.grey().is_some());
        assert_eq!(s.key(Key::Escape), Effect::Handled);
        assert!(s.grey().is_none());
        assert_eq!(s.key(Key::Escape), Effect::Pass, "then Esc is the prompt's (clear the input, cancel a run)");
    }

    #[test]
    fn right_with_a_row_chosen_moves_the_caret_and_closes_the_list() {
        let mut s = clause();
        s.key(Key::Up);
        assert_eq!(s.key(Key::RightAtEnd), Effect::Pass);
        assert!(!s.is_open() && s.chosen().is_none());
    }

    #[test]
    fn ctrl_space_opens_the_list_and_tab_without_grey_text_too() {
        let mut s = Suggest::none();
        assert_eq!(s.key(Key::Open), Effect::Fetch);
        assert_eq!(Suggest::none().key(Key::Tab), Effect::Fetch);
        let mut chosen = mid_word();
        chosen.key(Key::Up);
        assert_eq!(chosen.key(Key::Open), Effect::Handled, "with a row chosen: nothing");
    }

    #[test]
    fn typing_through_narrows_and_a_letter_that_does_not_fit_hides_both() {
        let mut s = mid_word();
        s.key(Key::Up);
        let text = "select * from orders where stat";
        assert!(s.typed(text, text.len()));
        assert_eq!(s.grey().unwrap().text, "us");
        assert_eq!(s.chosen(), None, "typing unchooses the row");
        assert_eq!(s.rows().iter().filter(|r| r.group() == Group::Words).count(), 1, "start_date no longer fits");
        let text = "select * from orders where statx";
        assert!(!s.typed(text, text.len()));
        assert!(s.is_empty(), "both hide until the next pause");
    }

    #[test]
    fn the_preferences_switch_parts_off() {
        let text = "select * from orders where ";
        let found = || Found { continuations: vec![cont("id = 1", false), cont("status = 'paid'", true)], recent: vec![recent("select 1")], ..Found::default() };
        let s = Suggest::build(text, text.len(), found());
        assert_eq!(s.rows()[0].text, "status = 'paid'", "the strong line leads, wherever History ranked it");
        let no_grey = Suggest::build_with(text, text.len(), found(), Switches { grey: false, ..Switches::default() });
        assert!(no_grey.grey().is_none() && no_grey.is_open(), "the list without grey text");
        let mut short = Suggest::build(text, text.len(), found());
        short.set_shortened(true, false);
        assert_eq!(short.hints().iter().map(|h| h.shortened).collect::<Vec<_>>(), vec![true, false], "Tab used ten times: a mark; ⌘→ still a keycap");
        let no_hints = Suggest::build_with(text, text.len(), found(), Switches { key_hints: false, ..Switches::default() });
        assert!(no_hints.grey().is_some() && no_hints.hints().is_empty());
        let no_history = Suggest::build_with(text, text.len(), found(), Switches { history: false, ..Switches::default() });
        assert!(no_history.is_empty(), "no history and no words: nothing, never an empty list");
    }

    #[test]
    fn words_continue_in_the_case_you_type() {
        assert_eq!(rest_of_word("sel", "SELECT").as_deref(), Some("ect"));
        assert_eq!(rest_of_word("SEL", "SELECT").as_deref(), Some("ECT"));
        assert_eq!(rest_of_word("cust", "customers").as_deref(), Some("omers"));
        assert_eq!(rest_of_word("CUST", "customers").as_deref(), Some("OMERS"));
        assert_eq!(rest_of_word("Cust", "customers").as_deref(), Some("omers"));
        assert_eq!(rest_of_word("orders", "orders"), None);
        assert_eq!(first_word_end("status = 'paid'"), 6);
        assert_eq!(first_word_end(" = 'paid'"), 2);
        assert_eq!(first_word_end("(select"), 1);
    }
}
