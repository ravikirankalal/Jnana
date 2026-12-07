//! Suggestions while you type (phase 13b, boards Main, Segment, Strong,
//! Fuzzy, Keys and Dismiss): the grey text after the caret and the list of
//! alternatives, and what each key does with them. No UI here; the tab
//! feeds it ([`crate::tab`]'s `ghost` module) and draws it.
//!
//! - **Grey text:** at most one. A strong History continuation (the rest
//!   of the clause or line, first word darker), else the rest of the word
//!   being typed, else after a space the next word from History.
//! - **The list:** Words (at most 4) and From your history (continuations,
//!   then whole recent queries), split by one rule. Mid-word Words lead; at
//!   a statement's start or after a word History leads. The grey text is
//!   always the top row.
//! - **Keys:** the table in `docs/PHASE13.md` ([`Suggest::key`]).

use std::ops::Range;

use jnana_db::Engine;
use lsp_types::CompletionItemKind;

/// Where suggestions are asked for at the caret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    /// The statement around the caret (to the caret at least).
    pub statement: Range<usize>,
    /// The statement from its start to the caret: what History is asked with.
    pub typed: String,
    /// Where an inserted word starts (what it replaces up to the caret).
    pub start: usize,
    pub qualifier: Option<String>,
    /// The word being typed, up to the caret, as the model takes it (empty
    /// when a whole keyword is typed and the next word is asked for).
    pub prefix: String,
    /// Whether to ask for Words at all, and with what text and offset:
    /// `text` itself, or with a space after a whole keyword (`space`).
    pub want_words: bool,
    pub words_text: String,
    pub words_offset: usize,
    /// Words were asked after a space added here: each insert starts with one.
    pub space: bool,
    /// The top Word is all but certain, so it may be the grey text even
    /// after a space (SET after `update t`, a join condition after ON).
    pub sure: bool,
}

/// What to ask for at `caret` in `text`; `None`: nothing (only white space
/// before the caret, unless the user asked). `invoked`: Ctrl+Space.
pub fn plan(text: &str, caret: usize, engine: Option<Engine>, invoked: bool) -> Option<Plan> {
    plan_with(text, caret, engine, invoked, &|_, _| false)
}

/// [`plan`], knowing names: `complete_name(text, caret)` tells whether the
/// word before the caret is a whole known name (a table, column or alias
/// no other name extends), so the next word is asked for after a space.
pub fn plan_with(text: &str, caret: usize, engine: Option<Engine>, invoked: bool, complete_name: &dyn Fn(&str, usize) -> bool) -> Option<Plan> {
    if !invoked && text[..caret].trim().is_empty() {
        return None;
    }
    let site = crate::complete::site(text, caret);
    let statement = match engine {
        Some(engine) => jnana_db::sql::statement_at(text, caret, engine),
        None => jnana_db::sql::statement_at_by(text, caret, &jnana_db::sql::LexRules::STANDARD),
    }
    .filter(|r| r.start <= caret)
    .map_or(caret..caret, |r| r.start..r.end.max(caret));
    let typed = text[statement.start..caret].to_string();
    // A whole keyword typed (`from`, `where`), or right after a closing
    // bracket, a quote or a number: the next word, after a space.
    let closed = |q: char| text[statement.start..caret].matches(q).count() % 2 == 0;
    let before = &text[..caret];
    // After a closing bracket or quote, a comma or an operator, a space
    // comes before the next word.
    let token_end = site.prefix.is_empty()
        && site.qualifier.is_none()
        && (before.ends_with([')', ',', '=', '<', '>']) || ['\'', '"', '`'].iter().any(|q| before.ends_with(*q) && closed(*q)));
    let keyword = crate::complete::completes_keyword(text, caret, engine);
    let name = !keyword && !site.prefix.is_empty() && site.qualifier.is_none() && complete_name(text, caret);
    if token_end || keyword || name {
        let words_text = format!("{} {}", &text[..caret], &text[caret..]);
        let after = caret + 1;
        // After a whole name the next keyword is a guess (a comma may come),
        // but SET after `update t`.
        let sure = if name {
            crate::complete::update_table(&words_text, after, engine)
        } else {
            after_on(&words_text[..after]) || crate::complete::next_is_known(&words_text, after, engine)
        } || crate::complete::pending_alias(&words_text, after, engine).is_some();
        let want_words = crate::complete::words_after_space(&words_text, after, engine) || sure;
        return Some(Plan {
            statement,
            typed,
            start: caret,
            qualifier: None,
            prefix: String::new(),
            want_words,
            words_text,
            words_offset: after,
            space: true,
            sure,
        });
    }
    let bare = site.prefix.is_empty() && site.qualifier.is_none();
    let sure = bare
        && (after_on(&text[..caret])
            || crate::complete::next_is_known(text, caret, engine)
            || crate::complete::pending_alias(text, caret, engine).is_some());
    let want_words = invoked || !bare || sure || (bare && crate::complete::words_after_space(text, caret, engine));
    Some(Plan {
        statement,
        typed,
        start: site.start,
        qualifier: site.qualifier,
        prefix: site.prefix,
        want_words,
        words_text: text.to_string(),
        words_offset: caret,
        space: false,
        sure,
    })
}

/// Right after the word ON and a space: a join condition comes next.
fn after_on(before: &str) -> bool {
    let t = before.trim_end();
    t.len() < before.len()
        && t.get(t.len().saturating_sub(2)..).is_some_and(|w| w.len() == 2 && w.eq_ignore_ascii_case("on"))
        && !t[..t.len() - 2].ends_with(|c: char| c.is_alphanumeric() || c == '_')
}

/// Whether `insert` is a quoted name whose inside starts with `prefix`
/// (case-insensitive): `"Full_Name"` for `full_n`.
fn quoted_match(prefix: &str, insert: &str) -> bool {
    let Some(q) = insert.chars().next().filter(|c| matches!(c, '"' | '`')) else { return false };
    let inner = &insert[q.len_utf8()..];
    !prefix.is_empty() && inner.get(..prefix.len()).is_some_and(|p| p.eq_ignore_ascii_case(prefix))
}

/// A statement compared as SQL: runs of whitespace as one space, no
/// trailing semicolon, case folded.
fn same_sql_key(sql: &str) -> String {
    let sql = sql.trim().trim_end_matches(';').trim_end();
    let mut out = String::with_capacity(sql.len());
    let mut quote: Option<char> = None;
    let mut space = false;
    for c in sql.chars() {
        match quote {
            // Inside a literal or a quoted name: as written.
            Some(q) => {
                out.push(c);
                if c == q {
                    quote = None;
                }
            }
            None if c.is_whitespace() => space = true,
            None => {
                if space && !out.is_empty() {
                    out.push(' ');
                }
                space = false;
                if matches!(c, '\'' | '"' | '`') {
                    quote = Some(c);
                }
                out.extend(c.to_lowercase());
            }
        }
    }
    out
}

/// Whether `before` ends on a clause keyword (`select`, `from `, `where`,
/// `order by `): after it, History's next word is grey text only when most
/// runs agree on it.
fn after_bare_keyword(before: &str) -> bool {
    let t = before.trim_end();
    let last = t.rsplit(|c: char| !(c.is_alphanumeric() || c == '_')).next().unwrap_or_default();
    ["select", "from", "where", "by", "set", "join", "on", "having", "and", "or", "distinct"]
        .iter()
        .any(|k| last.eq_ignore_ascii_case(k))
}

/// The kind word of a completion: "keyword", "table", "table · often
/// used", "view", "column", "schema".
pub fn kind_word(kind: Option<CompletionItemKind>, detail: Option<&str>) -> String {
    if let Some(d) = detail
        && d.ends_with("often used")
    {
        return d.to_string();
    }
    match kind {
        Some(CompletionItemKind::KEYWORD) | None => "keyword".into(),
        Some(CompletionItemKind::FIELD) => "column".into(),
        Some(CompletionItemKind::MODULE) => "schema".into(),
        _ => detail.and_then(|d| d.split(" in ").next()).unwrap_or("table").to_string(),
    }
}

/// At most this many Words rows.
pub const MAX_WORDS: usize = 4;
/// At most this many continuations, and whole recent queries.
pub const MAX_CONTINUATIONS: usize = 3;
pub const MAX_QUERIES: usize = 3;

/// A keyword, table or column for the word before the caret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Word {
    /// What goes in, replacing `start..caret` (the typed prefix).
    pub insert: String,
    /// The quiet kind word: "keyword", "table", "table · often used",
    /// "column", "schema".
    pub kind: String,
    /// Where the word being typed starts.
    pub start: usize,
}

/// The rest of the clause or line from a query run before.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cont {
    /// Text after the caret (may start with one space).
    pub insert: String,
    /// Within `insert`: what Tab takes.
    pub first_word: Range<usize>,
    /// Good enough to be the grey text.
    pub strong: bool,
    /// Its first word is what most History runs continue with here (a
    /// share of at least `DOMINANT_SHARE`): right after a bare clause
    /// keyword only such a word is grey text.
    pub dominant: bool,
    /// When it last ran ("07:12", "Mon").
    pub time: Option<String>,
}

/// A whole query from History matching what is typed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recent {
    pub sql: String,
    pub name: Option<String>,
    /// Char indices of the matched characters in the heading (the name, or
    /// the SQL when there is none).
    pub hits: Vec<usize>,
    pub time: Option<String>,
}

/// What the sources found for one caret.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Found {
    pub words: Vec<Word>,
    pub continuations: Vec<Cont>,
    pub recent: Vec<Recent>,
    /// The statement at the caret: what a whole query replaces.
    pub statement: Range<usize>,
    /// The top Word is all but certain (see [`Plan::sure`]).
    pub sure: bool,
}

/// Preferences › Editor switches the editor honours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Switches {
    pub grey: bool,
    pub words: bool,
    pub history: bool,
}

impl Default for Switches {
    fn default() -> Self {
        Self { grey: true, words: true, history: true }
    }
}

/// One row of the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Row {
    /// A word: the typed part, what is added, its kind.
    Word { typed: String, inserted: String, kind: String, insert: String, start: usize },
    /// A continuation: what is inserted at the caret.
    Cont { insert: String, first_word: Range<usize>, time: Option<String> },
    /// A whole query: replaces the statement.
    Query { sql: String, name: Option<String>, hits: Vec<usize>, time: Option<String> },
}

impl Row {
    pub fn is_word(&self) -> bool {
        matches!(self, Row::Word { .. })
    }

    pub fn is_query(&self) -> bool {
        matches!(self, Row::Query { .. })
    }

    /// The text the row adds at the caret (not for a whole query).
    pub fn added(&self) -> Option<&str> {
        match self {
            Row::Word { inserted, .. } => Some(inserted),
            Row::Cont { insert, .. } => Some(insert),
            Row::Query { .. } => None,
        }
    }
}

/// The grey text: `text` after the caret, of which `text[..first_end]` is
/// what Tab takes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grey {
    text: String,
    first_end: usize,
}

impl Grey {
    fn new(text: String, first_end: usize) -> Option<Self> {
        (!text.is_empty()).then(|| {
            let first_end = first_end.clamp(1, text.len());
            let first_end = (first_end..=text.len()).find(|i| text.is_char_boundary(*i)).unwrap_or(text.len());
            Self { text, first_end }
        })
    }

    /// All of it: what take-all inserts.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The first word: what Tab takes.
    pub fn first(&self) -> &str {
        &self.text[..self.first_end]
    }

    /// The rest after it ("" for one word).
    pub fn rest(&self) -> &str {
        &self.text[self.first_end..]
    }
}

/// A key the suggestions answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Tab,
    /// → with the caret at the end of its line.
    RightAtEnd,
    /// ⌘→ / Ctrl+→.
    TakeAll,
    Enter,
    Up,
    Down,
    Escape,
    /// Ctrl+Space / ⌥Esc.
    Open,
}

/// What a key does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    /// The editor handles the key as without suggestions.
    Pass,
    /// Taken; nothing changes in the text.
    Handled,
    /// Replace `range` with `text`; the caret goes after it. `took`: which
    /// grey-text key it was (for hint shortening).
    Edit { range: Range<usize>, text: String, took: Option<Took> },
    /// Fetch suggestions now (Ctrl+Space with none yet).
    Fetch,
}

/// Which grey-text key took text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Took {
    Tab,
    All,
}

/// Which group leads the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lead {
    Words,
    History,
}

/// The suggestions for one text and caret.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Suggest {
    text: String,
    caret: usize,
    statement: Range<usize>,
    rows: Vec<Row>,
    /// The first row of the second group, if both show.
    split: Option<usize>,
    grey: Option<Grey>,
    open: bool,
    chosen: Option<usize>,
}

/// Whether `c` belongs to a word.
fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$' || c == '#'
}

/// Whether only white space follows `caret` on its line.
pub fn at_line_end(text: &str, caret: usize) -> bool {
    text[caret..].split('\n').next().is_none_or(|rest| rest.trim().is_empty())
}

/// Where the first word of `text` ends: leading spaces, then a word, a
/// quoted string, or a run of other non-space characters.
pub fn first_word_end(text: &str) -> usize {
    let start = text.len() - text.trim_start().len();
    let rest = &text[start..];
    let mut chars = rest.char_indices();
    let Some((_, c)) = chars.next() else { return text.len() };
    let end = if c == '\'' || c == '"' || c == '`' {
        // To the closing quote; a doubled one (`'O''Brien'`) is inside.
        let q = c.len_utf8();
        let mut i = q;
        loop {
            match rest[i..].find(c) {
                None => break rest.len(),
                Some(j) if rest[i + j + q..].starts_with(c) => i += j + 2 * q,
                Some(j) => break i + j + q,
            }
        }
    } else if is_word(c) {
        rest.char_indices().find(|(_, c)| !is_word(*c)).map_or(rest.len(), |(i, _)| i)
    } else {
        rest.char_indices().find(|(_, c)| c.is_whitespace() || is_word(*c) || *c == '\'').map_or(rest.len(), |(i, _)| i)
    };
    start + end.max(c.len_utf8())
}

/// The rest of `word` after the typed `prefix` (case-insensitive), in the
/// case the user types keywords in: lower-case typing gets a lower-case
/// keyword. With nothing typed of the word (after `o.`), the whole word, in
/// the case of the typing before it (`lower_typing`).
pub fn rest_of_word(prefix: &str, word: &str, keyword: bool, lower_typing: bool) -> Option<String> {
    if word.len() <= prefix.len() || !word.is_char_boundary(prefix.len()) {
        return None;
    }
    if !word[..prefix.len()].eq_ignore_ascii_case(prefix) {
        return None;
    }
    let rest = &word[prefix.len()..];
    let lower = if prefix.is_empty() { lower_typing } else { prefix.chars().all(|c| !c.is_uppercase()) };
    // A keyword, or an unquoted upper-case name (folded by the engine, as
    // Oracle's are), follows lower-case typing.
    let folded = keyword || (!word.contains(['"', '`']) && !word.chars().any(char::is_lowercase));
    Some(if folded && lower { rest.to_lowercase() } else { rest.to_string() })
}

impl Suggest {
    /// Nothing suggested.
    pub fn none() -> Self {
        Self::default()
    }

    /// The suggestions for `text` at `caret`. `prefix`: the word being
    /// typed (empty after a space). Words are given best first, keywords
    /// marked by their kind "keyword".
    pub fn build(text: &str, caret: usize, prefix: &str, found: Found, on: Switches) -> Self {
        // In a word, or right after `alias.`.
        let mid_word = !prefix.is_empty() || text[..caret].ends_with('.');
        let lower_typing = text[..caret].chars().rev().find(|c| c.is_alphabetic()).is_none_or(char::is_lowercase);
        let words: Vec<Row> = if on.words {
            found
                .words
                .iter()
                .filter_map(|w| {
                    let Some(inserted) = rest_of_word(prefix, &w.insert, w.kind == "keyword", lower_typing) else {
                        // A quoted name (`"Full_Name"` for `full_n`): listed as
                        // a replacement, never grey text (it does not follow
                        // what is typed).
                        return quoted_match(prefix, &w.insert).then(|| Row::Word {
                            typed: String::new(),
                            inserted: w.insert.clone(),
                            kind: w.kind.clone(),
                            insert: w.insert.clone(),
                            start: w.start,
                        });
                    };
                    // In the typed case when the rest follows it.
                    let insert = if inserted.as_str() == &w.insert[prefix.len()..] { w.insert.clone() } else { format!("{prefix}{inserted}") };
                    Some(Row::Word { typed: prefix.to_string(), inserted, kind: w.kind.clone(), insert, start: w.start })
                })
                .take(MAX_WORDS)
                .collect()
        } else {
            Vec::new()
        };
        // A continuation that only finishes a listed word adds nothing.
        let mut conts: Vec<Cont> = if on.history {
            found
                .continuations
                .into_iter()
                .filter(|c| !c.insert.trim().is_empty())
                .filter(|c| !words.iter().any(|w| matches!(w, Row::Word { inserted, .. } if inserted.eq_ignore_ascii_case(c.insert.trim_end()))))
                .collect()
        } else {
            Vec::new()
        };
        // A strong continuation leads: it is the grey text.
        let strong = conts.iter().position(|c| c.strong);
        if let Some(ix) = strong {
            let c = conts.remove(ix);
            conts.insert(0, c);
        }
        conts.truncate(MAX_CONTINUATIONS);
        // The statement as it stands is no suggestion.
        let current = text.get(found.statement.clone()).map(str::trim).unwrap_or_default().to_string();
        let mut queries: Vec<Row> = if on.history {
            found
                .recent
                .into_iter()
                .filter(|q| q.sql.trim() != current)
                .take(MAX_QUERIES)
                .map(|q| Row::Query { sql: q.sql, name: q.name, hits: q.hits, time: q.time })
                .collect()
        } else {
            Vec::new()
        };
        // The grey text, and so which group leads.
        // Mid-word, Words lead and the grey text is the word's rest; else a
        // strong continuation is the rest of the clause; else the next word.
        // Right after `alias.` the first column is a guess: no grey text.
        let word_grey = !prefix.is_empty() || found.sure;
        // Right after `x.` History's guess is no surer than the Words': no
        // grey text from either (both stay in the list).
        let after_dot = prefix.is_empty() && text[..caret].ends_with('.');
        // Grey text only from a word that follows what is typed.
        let appendable = |w: &Row| matches!(w, Row::Word { typed, .. } if typed == prefix);
        let (grey, lead) = if mid_word && word_grey && let Some(Row::Word { inserted, .. }) = words.first().filter(|w| appendable(w)) {
            (Grey::new(inserted.clone(), inserted.len()), Lead::Words)
        } else if strong.is_some() && !after_dot {
            let c = &conts[0];
            (Grey::new(c.insert.clone(), c.first_word.end), Lead::History)
        } else if let Some(c) = conts.first().filter(|c| !after_dot && (c.dominant || !after_bare_keyword(&text[..caret]))) {
            let end = c.first_word.end.min(c.insert.len());
            (Grey::new(c.insert[..end].to_string(), end), Lead::History)
        } else if found.sure && let Some(Row::Word { inserted, .. }) = words.first().filter(|w| appendable(w)) {
            // After a space, where the next word is all but certain (SET
            // after `update t`, a join condition after ON): the top Word.
            (Grey::new(inserted.clone(), inserted.len()), Lead::Words)
        } else {
            // No grey text: Words lead mid-word, and where History has no
            // continuation (whole queries only).
            (None, if mid_word || (conts.is_empty() && !words.is_empty()) { Lead::Words } else { Lead::History })
        };
        // One row per statement: a continuation that completes to a whole
        // query's SQL goes, the named query staying; unless it is the grey
        // text's row (the top row equals the grey text), then the query goes.
        let grey_is_cont = grey.is_some() && matches!(lead, Lead::History) && !conts.is_empty();
        // Only when both rows make the same statement: with text after the
        // caret a continuation inserts before it, a whole query replaces it.
        let at_end = text.get(caret..found.statement.end.max(caret)).is_some_and(|t| t.trim().is_empty());
        let typed_stmt = text.get(found.statement.start.min(caret)..caret).unwrap_or_default();
        let mut ix = 0;
        conts.retain(|c| {
            let full = same_sql_key(&format!("{typed_stmt}{}", c.insert));
            let same = if at_end { queries.iter().position(|q| matches!(q, Row::Query { sql, .. } if same_sql_key(sql) == full)) } else { None };
            let keep = match same {
                Some(q) if ix == 0 && grey_is_cont => {
                    queries.remove(q);
                    true
                }
                Some(_) => false,
                None => true,
            };
            ix += 1;
            keep
        });
        let history: Vec<Row> = conts
            .into_iter()
            .map(|c| Row::Cont { insert: c.insert, first_word: c.first_word, time: c.time })
            .chain(queries)
            .collect();
        let (first, second) = match lead {
            Lead::Words => (words, history),
            Lead::History => (history, words),
        };
        let split = (!first.is_empty() && !second.is_empty()).then_some(first.len());
        let rows: Vec<Row> = first.into_iter().chain(second).collect();
        Self {
            text: text.to_string(),
            caret,
            statement: found.statement,
            open: !rows.is_empty(),
            rows,
            split,
            // Only at a line's end: text after the caret would sit under
            // the grey text (and Tab would take what cannot be seen).
            grey: if on.grey && at_line_end(text, caret) { grey } else { None },
            chosen: None,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.grey.is_none() && !self.open
    }

    /// The text and caret these suggestions are for.
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn caret(&self) -> usize {
        self.caret
    }

    /// The statement a whole query would replace.
    pub fn statement(&self) -> Range<usize> {
        self.statement.clone()
    }

    /// The grey text, while no row is chosen.
    pub fn grey(&self) -> Option<&Grey> {
        if self.chosen.is_some() { None } else { self.grey.as_ref() }
    }

    /// The rows, when the list shows.
    pub fn rows(&self) -> &[Row] {
        if self.open { &self.rows } else { &[] }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn split(&self) -> Option<usize> {
        if self.open { self.split } else { None }
    }

    pub fn chosen(&self) -> Option<usize> {
        self.chosen
    }

    pub fn chosen_row(&self) -> Option<&Row> {
        self.chosen.and_then(|i| self.rows.get(i))
    }

    /// Chooses row `ix` (a click).
    pub fn choose(&mut self, ix: usize) {
        if ix < self.rows.len() {
            self.open = true;
            self.chosen = Some(ix);
        }
    }

    /// What inserting row `ix` does.
    pub fn insert_row(&self, ix: usize) -> Option<Effect> {
        let caret = self.caret;
        Some(match self.rows.get(ix)? {
            // The whole word the caret is in: `custo|mer_id` loses `mer_id` too.
            Row::Word { insert, start, .. } => {
                let end = caret + self.text.get(caret..).map_or(0, |t| t.find(|c: char| !is_word(c)).unwrap_or(t.len()));
                Effect::Edit { range: *start..end, text: insert.clone(), took: None }
            }
            Row::Cont { insert, .. } => Effect::Edit { range: caret..caret, text: insert.clone(), took: None },
            Row::Query { sql, .. } => Effect::Edit { range: self.statement.clone(), text: sql.clone(), took: None },
        })
    }

    /// What `key` does (board Keys).
    pub fn key(&mut self, key: Key) -> Effect {
        let caret = self.caret;
        match key {
            Key::Tab => match (self.chosen, &self.grey) {
                (Some(ix), _) => self.insert_row(ix).unwrap_or(Effect::Pass),
                (None, Some(grey)) => Effect::Edit { range: caret..caret, text: grey.first().to_string(), took: Some(Took::Tab) },
                (None, None) => Effect::Pass,
            },
            Key::RightAtEnd | Key::TakeAll => match (self.chosen, &self.grey) {
                // The caret moves; the list closes.
                (Some(_), _) => {
                    self.chosen = None;
                    self.open = false;
                    Effect::Pass
                }
                (None, Some(grey)) => Effect::Edit { range: caret..caret, text: grey.text.clone(), took: Some(Took::All) },
                (None, None) => Effect::Pass,
            },
            Key::Enter => match self.chosen {
                Some(ix) => self.insert_row(ix).unwrap_or(Effect::Pass),
                None => Effect::Pass,
            },
            Key::Down => {
                if !self.open || self.rows.is_empty() {
                    return Effect::Pass;
                }
                self.chosen = Some(self.chosen.map_or(0, |i| (i + 1).min(self.rows.len() - 1)));
                Effect::Handled
            }
            Key::Up => match self.chosen {
                // The caret again.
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
                if self.chosen.is_some() {
                    self.chosen = None;
                } else if self.open {
                    self.open = false;
                } else if self.grey.is_some() {
                    self.grey = None;
                } else {
                    return Effect::Pass;
                }
                Effect::Handled
            }
            Key::Open => {
                if self.rows.is_empty() {
                    Effect::Fetch
                } else {
                    self.open = true;
                    Effect::Handled
                }
            }
        }
    }

    /// The text changed to `text` with the caret at `caret`. Typing that
    /// matches the grey text keeps it (shortened) and narrows the list;
    /// anything else hides both until the next fetch. Returns whether the
    /// suggestions still stand.
    pub fn typed(&mut self, text: &str, caret: usize) -> bool {
        if self.is_empty() {
            return false;
        }
        let old = &self.text;
        let fits = caret > self.caret
            && text.len() == old.len() + (caret - self.caret)
            && text.is_char_boundary(self.caret)
            && text.is_char_boundary(caret)
            && text[..self.caret] == old[..self.caret]
            && text[caret..] == old[self.caret..];
        let added = if fits { &text[self.caret..caret] } else { "" };
        let grey_fits = self.chosen.is_none() && self.grey.as_ref().is_some_and(|g| g.text.starts_with(added) && !added.is_empty());
        if !fits || added.is_empty() || (!grey_fits && self.grey.is_some()) {
            *self = Self::none();
            return false;
        }
        let shift = added.len();
        if let Some(grey) = self.grey.take() {
            let rest = grey.text[shift..].to_string();
            let first_end = if grey.first_end > shift { grey.first_end - shift } else { first_word_end(&rest) };
            self.grey = Grey::new(rest, first_end);
        }
        // Narrow the list to rows that go on with what was typed.
        let mut kept = Vec::new();
        let mut split = None;
        for (ix, row) in std::mem::take(&mut self.rows).into_iter().enumerate() {
            if self.split == Some(ix) && !kept.is_empty() {
                split = Some(kept.len());
            }
            let keep = match row {
                Row::Word { typed, inserted, kind, insert, start } => inserted
                    .strip_prefix(added)
                    .filter(|r| !r.is_empty())
                    .map(|r| Row::Word { typed: format!("{typed}{added}"), inserted: r.to_string(), kind, insert, start }),
                Row::Cont { insert, first_word, time } => insert.strip_prefix(added).filter(|r| !r.is_empty()).map(|r| {
                    let r = r.to_string();
                    let end = if first_word.end > shift { first_word.end - shift } else { first_word_end(&r) };
                    Row::Cont { insert: r, first_word: 0..end, time }
                }),
                // Past a `;` the statement range is stale: a whole query
                // would replace the next statement too.
                q @ Row::Query { .. } => (!added.contains(';')).then_some(q),
            };
            kept.extend(keep);
        }
        self.split = split.filter(|s| *s < kept.len());
        self.rows = kept;
        self.open = self.open && !self.rows.is_empty();
        self.chosen = None;
        self.text = text.to_string();
        self.caret = caret;
        if self.statement.end >= caret - shift {
            self.statement.end += shift;
        }
        if self.is_empty() {
            *self = Self::none();
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(insert: &str, kind: &str, start: usize) -> Word {
        Word { insert: insert.into(), kind: kind.into(), start }
    }

    fn cont(insert: &str, strong: bool) -> Cont {
        let end = first_word_end(insert);
        Cont { insert: insert.into(), first_word: 0..end, strong, dominant: true, time: Some("07:12".into()) }
    }

    fn recent(sql: &str) -> Recent {
        Recent { sql: sql.into(), name: Some("Paid orders".into()), hits: vec![0], time: None }
    }

    /// Board Main: mid-word, Words lead and the grey text is the word's rest.
    fn main_board() -> Suggest {
        let text = "select * from orders where st";
        let found = Found {
            words: vec![word("status", "column", 27), word("STATEMENT", "keyword", 27)],
            continuations: vec![cont("atus = 'paid'", false)],
            recent: vec![recent("select * from orders where status = 'paid'")],
            statement: 0..text.len(),
            sure: false,
        };
        Suggest::build(text, text.len(), "st", found, Switches::default())
    }

    /// Board Segment: after `where `, a strong continuation is the grey text
    /// and History leads.
    fn segment_board() -> Suggest {
        let text = "select id, total from orders where ";
        let found = Found {
            words: Vec::new(),
            continuations: vec![cont("customer_id = 1042", false), cont("status = 'paid' and placed_at >= date_trunc('month', now())", true)],
            recent: vec![recent("select id, total from orders where status = 'paid'")],
            statement: 0..text.len(),
            sure: false,
        };
        Suggest::build(text, text.len(), "", found, Switches::default())
    }

    #[test]
    fn mid_word_words_lead_and_the_grey_text_is_the_word() {
        let s = main_board();
        assert_eq!(s.grey().map(|g| g.text.as_str()), Some("atus"));
        assert!(s.rows()[0].is_word(), "Words lead mid-word");
        assert_eq!(s.split(), Some(2), "one rule between the groups");
        assert!(matches!(&s.rows()[1], Row::Word { inserted, .. } if inserted == "atement"), "keywords in the typed case");
        assert_eq!(s.chosen(), None, "nothing chosen until ↓");
    }

    #[test]
    fn after_a_word_a_strong_continuation_leads_with_its_first_word_darker() {
        let s = segment_board();
        let g = s.grey().unwrap();
        assert_eq!(g.first(), "status");
        assert!(g.rest().starts_with(" = 'paid'"));
        assert!(matches!(&s.rows()[0], Row::Cont { insert, .. } if insert.starts_with("status")), "the grey text is the top row");
        assert!(s.rows().last().unwrap().is_query());
    }

    #[test]
    fn after_a_bare_keyword_only_a_dominant_next_word_is_grey() {
        let text = "select ";
        let mut split = cont("*", false);
        split.dominant = false;
        let found = || Found {
            words: vec![word("id", "column", 7)],
            continuations: vec![split.clone(), cont("id, email", false)],
            recent: vec![recent("select * from orders")],
            statement: 0..text.len(),
            sure: false,
        };
        let s = Suggest::build(text, text.len(), "", found(), Switches::default());
        assert!(s.grey().is_none(), "History is split: no grey text");
        assert!(!s.rows().is_empty() && s.chosen().is_none());
        // Past the keyword the old rule holds: the top continuation's word.
        let text = "select id, ";
        let s = Suggest::build(text, text.len(), "", Found { statement: 0..text.len(), ..found() }, Switches::default());
        assert_eq!(s.grey().map(|g| g.text.as_str()), Some("*"));
    }

    #[test]
    fn a_continuation_that_completes_a_listed_query_is_one_row() {
        let text = "select * from orders wh";
        let found = |strong: bool| Found {
            words: vec![word("WHERE", "keyword", 21)],
            continuations: vec![cont("ere status = 'paid'", strong), cont("ere total > 100", false)],
            recent: vec![recent("select * from orders  where status = 'paid';")],
            statement: 0..text.len(),
            sure: false,
        };
        // Mid-word the word is the grey text: the named query stays.
        let s = Suggest::build(text, text.len(), "wh", found(true), Switches::default());
        let rows = s.rows();
        assert!(!rows.iter().any(|r| matches!(r, Row::Cont { insert, .. } if insert.starts_with("ere status"))));
        assert_eq!(rows.iter().filter(|r| r.is_query()).count(), 1);
        assert!(rows.iter().any(|r| matches!(r, Row::Cont { insert, .. } if insert == "ere total > 100")), "others stay");
        // After a space the continuation is the grey text: it stays on top
        // and the query goes.
        let text = "select * from orders ";
        let found = Found {
            continuations: vec![cont("where status = 'paid'", true)],
            recent: vec![recent("select * from orders where status = 'paid'")],
            statement: 0..text.len(),
            ..Found::default()
        };
        let s = Suggest::build(text, text.len(), "", found, Switches::default());
        assert!(matches!(&s.rows()[0], Row::Cont { insert, .. } if insert.starts_with("where status")), "the top row equals the grey text");
        assert!(!s.rows().iter().any(|r| r.is_query()));
    }

    #[test]
    fn review_cases_of_the_model() {
        // No grey text right after `o.`, from History either; rows stay.
        let text = "select o.";
        let found = Found { continuations: vec![cont("id, o.total", true)], words: vec![word("id", "column", 9)], statement: 0..9, ..Found::default() };
        let s = Suggest::build(text, 9, "", found, Switches::default());
        assert!(s.grey().is_none());
        assert_eq!(s.rows().len(), 2, "both rows stay selectable");
        // Literals keep their case when rows are compared.
        assert_ne!(same_sql_key("select 'IN'"), same_sql_key("select 'in'"));
        assert_eq!(same_sql_key("SELECT  'IN' ;"), same_sql_key("select 'IN'"));
        // Text after the caret: the continuation and the whole query differ.
        let text = "select 1 + 3";
        let found = Found {
            continuations: vec![cont(" + 2", false)],
            recent: vec![recent("select 1 + 2")],
            statement: 0..text.len(),
            ..Found::default()
        };
        let s = Suggest::build(text, 8, "", found, Switches::default());
        assert!(s.rows().iter().any(|r| r.is_query()), "the whole query stays");
        // A word chosen inside a word replaces all of it.
        let text = "select customer_id from orders";
        let found = Found { words: vec![word("customer_id", "column", 7)], statement: 0..text.len(), ..Found::default() };
        let s = Suggest::build(text, 12, "custo", found, Switches::default());
        assert_eq!(s.insert_row(0), Some(Effect::Edit { range: 7..18, text: "customer_id".into(), took: None }));
        // A quoted name stays listed, as a replacement, never grey.
        let text = "select full_n";
        let found = Found { words: vec![word("\"Full_Name\"", "column", 7)], statement: 0..text.len(), ..Found::default() };
        let s = Suggest::build(text, text.len(), "full_n", found, Switches::default());
        assert!(s.grey().is_none());
        assert_eq!(s.insert_row(0), Some(Effect::Edit { range: 7..13, text: "\"Full_Name\"".into(), took: None }));
        // A doubled quote is inside the token Tab takes.
        assert_eq!(first_word_end(" 'O''Brien' and"), 11);
        // Past a typed `;` no whole query can replace the next statement.
        let text = "select 1 select 2";
        let found = Found { recent: vec![recent("select 10")], continuations: vec![cont("; -- x", false)], statement: 0..8, ..Found::default() };
        let mut s = Suggest::build(text, 8, "", found, Switches { grey: false, ..Switches::default() });
        let typed = "select 1; select 2";
        s.typed(typed, 9);
        assert!(!s.rows().iter().any(|r| r.is_query()));
    }

    #[test]
    fn tab_takes_one_word_and_take_all_the_rest() {
        let mut s = segment_board();
        let caret = s.caret();
        assert_eq!(s.key(Key::Tab), Effect::Edit { range: caret..caret, text: "status".into(), took: Some(Took::Tab) });
        // The edit lands: the grey text goes on.
        let text = format!("{}status", s.text());
        assert!(s.typed(&text, caret + 6));
        assert_eq!(s.grey().unwrap().first(), " =");
        let caret = s.caret();
        match s.key(Key::TakeAll) {
            Effect::Edit { range, text, took } => {
                assert_eq!(range, caret..caret);
                assert!(text.ends_with("now())"));
                assert_eq!(took, Some(Took::All));
            }
            other => panic!("{other:?}"),
        }
        let mut s = segment_board();
        assert!(matches!(s.key(Key::RightAtEnd), Effect::Edit { took: Some(Took::All), .. }), "→ at the line's end too");
    }

    #[test]
    fn without_grey_text_tab_and_arrows_work_as_before() {
        let mut s = Suggest::none();
        for key in [Key::Tab, Key::RightAtEnd, Key::TakeAll, Key::Enter, Key::Up, Key::Down, Key::Escape] {
            assert_eq!(s.key(key), Effect::Pass, "{key:?}");
        }
        assert_eq!(s.key(Key::Open), Effect::Fetch, "Ctrl+Space asks");
    }

    #[test]
    fn down_chooses_up_gives_the_caret_back_enter_inserts() {
        let mut s = main_board();
        assert_eq!(s.key(Key::Enter), Effect::Pass, "Enter is a new line until a row is chosen");
        assert_eq!(s.key(Key::Down), Effect::Handled);
        assert_eq!(s.chosen(), Some(0));
        assert_eq!(s.grey(), None, "the grey text becomes the chosen row");
        assert_eq!(s.key(Key::Down), Effect::Handled);
        assert_eq!(s.key(Key::Up), Effect::Handled);
        assert_eq!(s.key(Key::Up), Effect::Handled);
        assert_eq!(s.chosen(), None, "↑ from the first row gives the caret back");
        assert_eq!(s.key(Key::Up), Effect::Pass);
        s.key(Key::Down);
        assert_eq!(s.key(Key::Enter), Effect::Edit { range: 27..29, text: "status".into(), took: None });
        let mut s = main_board();
        s.key(Key::Down);
        assert_eq!(s.key(Key::Tab), Effect::Edit { range: 27..29, text: "status".into(), took: None }, "Tab inserts the row");
    }

    #[test]
    fn a_whole_query_replaces_the_statement() {
        let mut s = main_board();
        let last = s.rows().len() - 1;
        s.choose(last);
        assert_eq!(
            s.key(Key::Enter),
            Effect::Edit { range: 0..29, text: "select * from orders where status = 'paid'".into(), took: None }
        );
    }

    #[test]
    fn a_chosen_row_and_take_all_moves_the_caret_and_closes() {
        let mut s = main_board();
        s.key(Key::Down);
        assert_eq!(s.key(Key::TakeAll), Effect::Pass);
        assert!(!s.is_open());
    }

    #[test]
    fn escape_unchooses_then_hides_the_list_then_the_grey_text() {
        let mut s = main_board();
        s.key(Key::Down);
        assert_eq!(s.key(Key::Escape), Effect::Handled);
        assert_eq!(s.chosen(), None);
        assert!(s.is_open());
        assert_eq!(s.key(Key::Escape), Effect::Handled);
        assert!(!s.is_open());
        assert!(s.grey().is_some());
        assert_eq!(s.key(Key::Escape), Effect::Handled);
        assert!(s.grey().is_none());
        assert_eq!(s.key(Key::Escape), Effect::Pass, "then Esc is the editor's again");
        let mut s = main_board();
        s.key(Key::Escape);
        assert_eq!(s.key(Key::Open), Effect::Handled, "Ctrl+Space brings the list back");
        assert!(s.is_open());
    }

    #[test]
    fn typing_through_keeps_and_narrows_a_letter_that_does_not_fit_hides() {
        let mut s = main_board();
        let text = format!("{}a", s.text());
        assert!(s.typed(&text, s.caret() + 1));
        assert_eq!(s.grey().unwrap().text, "tus");
        assert_eq!(s.rows().iter().filter(|r| r.is_word()).count(), 2, "statement still fits");
        let text = format!("{}tu", s.text());
        assert!(s.typed(&text, s.caret() + 2));
        assert_eq!(s.grey().unwrap().text, "s");
        assert_eq!(s.rows().iter().filter(|r| r.is_word()).count(), 1, "STATEMENT no longer fits");
        let text = format!("{}x", s.text());
        assert!(!s.typed(&text, s.caret() + 1));
        assert!(s.is_empty());
    }

    #[test]
    fn switches_turn_parts_off_and_the_list_is_never_empty() {
        let text = "select * from orders where st";
        let found = Found { words: vec![word("status", "column", 27)], statement: 0..text.len(), ..Found::default() };
        let s = Suggest::build(text, text.len(), "st", found.clone(), Switches { grey: false, ..Switches::default() });
        assert!(s.grey().is_none());
        assert!(s.is_open());
        let s = Suggest::build(text, text.len(), "st", found, Switches { words: false, ..Switches::default() });
        assert!(s.is_empty(), "no words, no history: nothing shows");
    }

    #[test]
    fn grey_text_only_at_a_line_end() {
        let text = "select * from orders where  -- note";
        let caret = "select * from orders where ".len();
        let found = Found { continuations: vec![cont("status = 'paid'", true)], statement: 0..text.len(), ..Found::default() };
        let mut s = Suggest::build(text, caret, "", found, Switches::default());
        assert!(s.grey().is_none());
        assert!(!s.rows().is_empty(), "the list still shows");
        assert_eq!(s.key(Key::Tab), Effect::Pass);
    }

    #[test]
    fn mid_word_the_word_leads_over_a_strong_continuation_and_takes_the_typed_case() {
        let text = "select id from cust";
        let found = Found {
            words: vec![word("CUSTOMERS", "table · often used", 15), word("\"Custom\"", "table", 15)],
            continuations: vec![cont("omers", true)],
            statement: 0..text.len(),
            ..Found::default()
        };
        let s = Suggest::build(text, text.len(), "cust", found, Switches::default());
        assert_eq!(s.grey().map(|g| g.text.as_str()), Some("omers"));
        assert!(s.rows()[0].is_word());
        assert!(matches!(&s.rows()[0], Row::Word { inserted, insert, .. } if inserted == "omers" && insert == "customers"));
    }

    #[test]
    fn a_whole_keyword_asks_for_the_next_word_after_a_space() {
        let p = plan("select * from", 13, Some(Engine::Postgres), false).unwrap();
        assert!(p.space && p.want_words && p.prefix.is_empty());
        assert_eq!((p.words_text.as_str(), p.words_offset), ("select * from ", 14));
        // After a closing quote, a space comes first; not after an opening one.
        assert!(plan("select * from t where a = 'x'", 29, Some(Engine::Postgres), false).unwrap().space);
        assert!(!plan("select * from t where a = '", 27, Some(Engine::Postgres), false).unwrap().space);
        // `or` might be `order`: still a word being typed.
        let p = plan("select * from t where a = 1 or", 30, Some(Engine::Postgres), false).unwrap();
        assert!(!p.space && p.prefix == "or");
        // SET after `update t`: sure enough for grey text after a space.
        let p = plan("update customers ", 17, Some(Engine::Postgres), false).unwrap();
        assert!(p.sure && p.want_words);
        // A value after `=`: no Words asked after the space.
        let p = plan("select * from t where a = ", 26, Some(Engine::Postgres), false).unwrap();
        assert!(!p.sure);
    }

    #[test]
    fn after_a_space_a_sure_word_is_grey_and_words_lead_without_continuations() {
        let text = "update customers ";
        let found = Found { words: vec![word("SET", "keyword", text.len())], statement: 0..text.len(), sure: true, ..Found::default() };
        let s = Suggest::build(text, text.len(), "", found, Switches::default());
        assert_eq!(s.grey().map(|g| g.text.as_str()), Some("set"));
        let found = Found {
            words: vec![word("status", "column", text.len())],
            recent: vec![recent("select 1")],
            statement: 0..text.len(),
            ..Found::default()
        };
        let s = Suggest::build(text, text.len(), "", found, Switches::default());
        assert!(s.grey().is_none(), "a guess is not grey text");
        assert!(s.rows()[0].is_word(), "Words lead when History has only whole queries");
        // Right after `o.`, the first column is a guess too.
        let text = "select o.";
        let found = Found { words: vec![word("id", "column", text.len())], statement: 0..text.len(), ..Found::default() };
        let s = Suggest::build(text, text.len(), "", found, Switches::default());
        assert!(s.grey().is_none() && s.rows()[0].is_word());
    }

    #[test]
    fn first_words() {
        assert_eq!(first_word_end("status = 1"), 6);
        assert_eq!(first_word_end(" = 'paid'"), 2);
        assert_eq!(first_word_end(" 'paid' and"), 7);
        assert_eq!(first_word_end(">= now()"), 2);
        assert_eq!(rest_of_word("wh", "WHERE", true, true).as_deref(), Some("ere"));
        assert_eq!(rest_of_word("Wh", "WHERE", true, true).as_deref(), Some("ERE"));
        assert_eq!(rest_of_word("ord", "orders", false, true).as_deref(), Some("ers"));
        assert_eq!(rest_of_word("x", "orders", false, true), None);
    }
}
