//! Suggestions from History while you type (phase 13): the rest of the
//! clause or line from queries run before on this connection
//! ([`crate::History::continuations`]), and whole recent queries matched
//! fuzzily ([`crate::History::recent_matching`]). No UI here.
//!
//! Typed text and History are compared word by word with the normalisation
//! that decides "the same query" (comments and whitespace ignored, keywords
//! and unquoted identifiers in any case), so `SELECT  *\nFROM Orders` and
//! `select * from orders` continue alike. Clause ends come from
//! `jnana_db::sql` tokens with each engine's lexical rules.
//!
//! Speed: each connection's History rows are read once per History change
//! and lexed once per engine, then kept in memory ([`Cache`]); a keystroke
//! only compares words. The first call after a change reads `history.db`,
//! so callers run these off the UI thread (after the input debounce).

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use parking_lot::Mutex;

use crate::Engine;
use crate::history::{NamedBy, NormWord, norm_words};
use crate::sql::TokenKind;

pub use crate::fuzzy::Match;

/// The rest of a clause or line from a query run before.
#[derive(Debug, Clone, PartialEq)]
pub struct Continuation {
    /// Text after the caret, to the end of the clause or the line. It starts
    /// with one space when the typed text ends on a whole word and History
    /// has a space there; a line break in History becomes that space.
    pub insert: String,
    /// Within `insert`: what Tab takes (the rest of the current word, or
    /// the next word; leading space included).
    pub first_word: Range<usize>,
    /// Higher is better: recency and runs.
    pub score: i32,
    /// Good enough to be the grey text: at least 2 runs, or a run in the
    /// last 7 days, and the clause typed so far is at least 6 characters or
    /// a whole clause keyword.
    ///
    /// Right after a bare clause keyword (the current clause typed so far
    /// is only its keyword: `select `, `from `, `where`), it also needs a
    /// [`Continuation::share`] of at least [`DOMINANT_SHARE`], so History's
    /// grey text shows there only when one next word clearly dominates.
    pub strong: bool,
    /// Runs of every History query this continuation came from.
    pub run_count: u32,
    pub last_run: DateTime<Utc>,
    /// Of all History runs that continue at this point, the share (0 to 1)
    /// whose next word is this continuation's first word (compared
    /// normalised: `WHERE` and `where` are one word). A query counts its
    /// runs, an imported one once.
    pub share: f32,
}

/// The share a continuation's first word needs to be grey text right after
/// a bare clause keyword (`select `, `from `).
pub const DOMINANT_SHARE: f32 = 0.6;

/// A whole query from History matching what is typed.
#[derive(Debug, Clone, PartialEq)]
pub struct RecentQuery {
    /// Its most recent text, as written.
    pub sql: String,
    pub name: Option<String>,
    pub named_by: Option<NamedBy>,
    pub score: i32,
    /// Char indices of the matched characters in the row's heading: `name`
    /// when the query has one, else `sql`. Empty when a named query matched
    /// only by its SQL, or nothing was typed.
    pub hits: Vec<usize>,
    pub last_run: DateTime<Utc>,
    pub run_count: u32,
}

/// Queries per connection kept for suggestions (the most recently run).
pub(crate) const POOL_MAX: usize = 2000;

/// Each connection's History rows, kept until History changes.
#[derive(Default)]
pub(crate) struct Cache {
    pools: Mutex<HashMap<uuid::Uuid, Arc<Pool>>>,
    /// Often used columns per (connection, days): table (lower-cased) →
    /// columns, with the History generation and when they were counted.
    columns: Mutex<HashMap<(uuid::Uuid, u32), ColumnCounts>>,
}

type ColumnMap = Arc<HashMap<String, Vec<(String, u32)>>>;

struct ColumnCounts {
    generation: u64,
    at: std::time::Instant,
    map: ColumnMap,
}

/// How long column counts stay without a History change (the `days`
/// window moves on).
const COLUMNS_FRESH: std::time::Duration = std::time::Duration::from_secs(600);

pub(crate) struct Pool {
    generation: u64,
    rows: Vec<Row>,
    /// Each row's words, per engine's lexical rules, made on first use.
    words: Mutex<HashMap<Engine, Arc<Vec<Vec<NormWord>>>>>,
}

pub(crate) struct Row {
    pub text: String,
    pub name: Option<String>,
    pub named_by: Option<NamedBy>,
    pub run_count: u32,
    pub last_run: DateTime<Utc>,
}

impl Cache {
    /// The rows of `connection` at History `generation`, read with `load`
    /// when not cached yet or History changed since.
    pub(crate) fn pool(
        &self,
        connection: uuid::Uuid,
        generation: u64,
        load: impl FnOnce() -> anyhow::Result<Vec<Row>>,
    ) -> anyhow::Result<Arc<Pool>> {
        if let Some(p) = self.pools.lock().get(&connection)
            && p.generation == generation
        {
            return Ok(p.clone());
        }
        // Read without holding the map: other connections stay served.
        let rows = load()?;
        let pool = Arc::new(Pool { generation, rows, words: Mutex::new(HashMap::new()) });
        self.pools.lock().insert(connection, pool.clone());
        Ok(pool)
    }
}

impl Cache {
    /// Often used columns of `connection` over `days`, counted with `count`
    /// when not cached, History changed, or they are older than 10 minutes.
    pub(crate) fn columns(
        &self,
        connection: uuid::Uuid,
        days: u32,
        generation: u64,
        count: impl FnOnce() -> anyhow::Result<HashMap<String, Vec<(String, u32)>>>,
    ) -> anyhow::Result<ColumnMap> {
        if let Some(c) = self.columns.lock().get(&(connection, days))
            && c.generation == generation
            && c.at.elapsed() < COLUMNS_FRESH
        {
            return Ok(c.map.clone());
        }
        let map = Arc::new(count()?);
        self.columns.lock().insert((connection, days), ColumnCounts { generation, at: std::time::Instant::now(), map: map.clone() });
        Ok(map)
    }
}

impl Pool {
    pub(crate) fn rows(&self) -> &[Row] {
        &self.rows
    }

    fn words(&self, engine: Engine) -> Arc<Vec<Vec<NormWord>>> {
        if let Some(w) = self.words.lock().get(&engine) {
            return w.clone();
        }
        let rules = engine.dialect().lex_rules();
        let w: Arc<Vec<Vec<NormWord>>> = Arc::new(self.rows.iter().map(|r| norm_words(&r.text, rules)).collect());
        self.words.lock().insert(engine, w.clone());
        w
    }
}

// ---------------------------------------------------------------------------
// Continuations
// ---------------------------------------------------------------------------

/// [`crate::History::continuations`] over a pool, at `now`.
pub(crate) fn continuations(pool: &Pool, typed: &str, engine: Engine, limit: usize, now: DateTime<Utc>) -> Vec<Continuation> {
    let words = pool.words(engine);
    continuations_in(pool.rows().iter().zip(words.iter()), typed, engine, limit, now)
}

fn continuations_in<'a>(
    rows: impl Iterator<Item = (&'a Row, &'a Vec<NormWord>)>,
    typed: &str,
    engine: Engine,
    limit: usize,
    now: DateTime<Utc>,
) -> Vec<Continuation> {
    if limit == 0 {
        return Vec::new();
    }
    let rules = engine.dialect().lex_rules();
    // Inside a comment an insert would land in the comment: nothing.
    if caret_in_comment(typed, rules) {
        return Vec::new();
    }
    let t = Typed::new(typed, rules, engine);
    // A finished statement continues nothing.
    if t.words.last().is_some_and(|w| ends_statement(w)) {
        return Vec::new();
    }
    // Deduplicated by the normalised insert: the newest spelling wins, runs add up.
    let mut seen: HashMap<String, usize> = HashMap::new();
    let mut out: Vec<Continuation> = Vec::new();
    // Runs per next word, for `share`; each continuation's next word.
    let mut next_runs: HashMap<String, u64> = HashMap::new();
    let mut total_runs: u64 = 0;
    let mut next_of: Vec<String> = Vec::new();
    for (row, cand) in rows {
        let Some((insert, first_word, complete_keyword, next)) = continue_one(&t, &row.text, cand, engine) else {
            continue;
        };
        let weight = u64::from(row.run_count.max(1));
        total_runs += weight;
        *next_runs.entry(next.clone()).or_default() += weight;
        let key = crate::history::normalize(&insert, engine);
        if key.is_empty() {
            continue;
        }
        let typed_ok = t.clause_chars >= 6 || (t.clause_is_keyword && complete_keyword);
        match seen.get(&key) {
            Some(&i) => {
                let c = &mut out[i];
                c.run_count = c.run_count.saturating_add(row.run_count);
                if row.last_run > c.last_run {
                    c.last_run = row.last_run;
                    c.insert = insert;
                    c.first_word = first_word;
                    next_of[i] = next;
                }
            }
            None => {
                seen.insert(key, out.len());
                next_of.push(next);
                out.push(Continuation {
                    insert,
                    first_word,
                    score: 0,
                    // Filled below, once runs are summed.
                    strong: typed_ok,
                    run_count: row.run_count,
                    last_run: row.last_run,
                    share: 0.0,
                });
            }
        }
    }
    for (c, next) in out.iter_mut().zip(&next_of) {
        c.score = rank(c.run_count, c.last_run, now);
        c.share = if total_runs == 0 { 0.0 } else { next_runs.get(next).copied().unwrap_or(0) as f32 / total_runs as f32 };
        let recent = now.signed_duration_since(c.last_run) <= chrono::Duration::days(7);
        let dominant = !t.clause_is_keyword || c.share >= DOMINANT_SHARE;
        c.strong = c.strong && (c.run_count >= 2 || recent) && dominant;
    }
    out.sort_by(|a, b| b.score.cmp(&a.score).then(b.last_run.cmp(&a.last_run)).then(a.insert.cmp(&b.insert)));
    out.truncate(limit);
    out
}

/// Whether the end of `src` (the caret) is inside a comment: a line comment
/// not yet ended by a line break, or a block comment not yet closed.
fn caret_in_comment(src: &str, rules: &crate::sql::LexRules) -> bool {
    let Some(last) = crate::sql::lex(src, rules).pop() else { return false };
    if last.kind != TokenKind::Comment || last.end != src.len() {
        return false;
    }
    let text = &src[last.start..last.end];
    if text.starts_with("/*") {
        !(text.len() >= 4 && text.ends_with("*/"))
    } else {
        !text.ends_with(['\n', '\r'])
    }
}

/// Recency and runs: a query run today outranks one run often long ago,
/// and among equally recent ones the more often run leads.
pub(crate) fn rank(run_count: u32, last_run: DateTime<Utc>, now: DateTime<Utc>) -> i32 {
    let days = (now.signed_duration_since(last_run).num_minutes().max(0) as f64) / 1440.0;
    let runs = (1.0 + run_count as f64).ln() * 120.0;
    let recency = 600.0 / (1.0 + days);
    (runs + recency).round() as i32
}

/// What is typed, as words.
struct Typed<'a> {
    src: &'a str,
    words: Vec<NormWord>,
    /// The typed text ends inside its last word (no space after it).
    partial: bool,
    /// Characters typed since the current clause began (trimmed).
    clause_chars: usize,
    /// The current clause so far is only its keyword ("where", "order by").
    clause_is_keyword: bool,
}

impl<'a> Typed<'a> {
    fn new(src: &'a str, rules: &crate::sql::LexRules, engine: Engine) -> Self {
        let words = norm_words(src, rules);
        let partial = words.last().is_some_and(|w| w.end == src.len());
        let (clause_chars, clause_is_keyword) = match (0..words.len()).rev().find_map(|i| clause_start(&words, i, engine).map(|n| (i, n))) {
            Some((i, n)) => (src[words[i].start..].trim().chars().count(), i + n == words.len()),
            None => (src.trim().chars().count(), false),
        };
        Self { src, words, partial, clause_chars, clause_is_keyword }
    }
}

/// One History query continued after `t`: the insert, its first word, and
/// whether the typed last word is a whole word of the query (so a typed
/// clause keyword is complete, not the start of a longer word).
fn continue_one(t: &Typed, text: &str, cand: &[NormWord], engine: Engine) -> Option<(String, Range<usize>, bool, String)> {
    let n = t.words.len();
    if cand.len() < n {
        return None;
    }
    // Every typed word but a partial last one matches exactly.
    let exact = if t.partial { n - 1 } else { n };
    if t.words[..exact].iter().zip(cand).any(|(a, b)| a.text != b.text) {
        return None;
    }
    let mut lead = String::new();
    let (body_start, search_from, complete) = if t.partial {
        let last = &t.words[n - 1];
        let c = &cand[n - 1];
        if !c.text.starts_with(&last.text) {
            return None;
        }
        if c.text.len() > last.text.len() {
            // Mid-word: the rest of this word, then on.
            let typed_chars = t.src[last.start..last.end].chars().count();
            let skip: usize = text[c.start..c.end].chars().take(typed_chars).map(char::len_utf8).sum();
            (c.start + skip, n, false)
        } else {
            // The word is whole: on from the next one, after a space when
            // History has one.
            let next = cand.get(n)?;
            if next.start > c.end {
                lead.push(' ');
            }
            (next.start, n + 1, true)
        }
    } else {
        let next = cand.get(n)?;
        (next.start, n + 1, true)
    };
    // The end: the next clause at the caret's depth, a bracket closing
    // past it, the statement's end, or the line's end, whichever is first.
    let mut end = text.len();
    let mut depth = 0i32;
    for (i, w) in cand.iter().enumerate().skip(search_from.saturating_sub(1)) {
        // The rest of a half-typed word holds no bracket or clause.
        if w.start < body_start {
            continue;
        }
        if ends_statement(w) {
            end = w.start;
            break;
        }
        match w.text.as_str() {
            "(" => depth += 1,
            ")" => {
                depth -= 1;
                if depth < 0 {
                    end = w.start;
                    break;
                }
            }
            _ => {}
        }
        if i >= search_from && depth == 0 && clause_start(cand, i, engine).is_some() {
            end = w.start;
            break;
        }
    }
    if let Some(nl) = text[body_start..end].find(['\n', '\r']) {
        end = body_start + nl;
    }
    let body = text[body_start..end].trim_end();
    if body.is_empty() {
        return None;
    }
    // The first word: to the end of the word the body starts in.
    let next = cand.iter().find(|w| w.end > body_start);
    let first_end = next.map(|w| w.end.min(body_start + body.len()) - body_start).unwrap_or(body.len());
    let insert = format!("{lead}{body}");
    let first_word = 0..lead.len() + first_end;
    // The next word as normalised (whole, also when half typed).
    let next = next.map(|w| w.text.clone()).unwrap_or_default();
    Some((insert, first_word, complete, next))
}

fn ends_statement(w: &NormWord) -> bool {
    matches!(w.kind, TokenKind::Semicolon | TokenKind::SlashLine)
}

fn is_word(w: &NormWord) -> bool {
    matches!(w.kind, TokenKind::Keyword | TokenKind::Ident | TokenKind::Function | TokenKind::Type)
}

/// Whether a clause starts at word `i`, and how many words its keyword
/// takes ("where" 1, "order by" 2, "left outer join" 3).
pub(crate) fn clause_start(words: &[NormWord], i: usize, engine: Engine) -> Option<usize> {
    let w = words.get(i).filter(|w| is_word(w))?;
    let at = |k: usize| words.get(i + k).filter(|w| is_word(w)).map(|w| w.text.as_str());
    let prev = i.checked_sub(1).and_then(|p| words.get(p)).filter(|w| is_word(w)).map(|w| w.text.as_str());
    const JOINERS: &[&str] = &["left", "right", "full", "inner", "cross", "natural", "outer"];
    match w.text.as_str() {
        "select" | "from" | "where" | "having" | "offset" | "fetch" | "returning" | "values" | "union" | "intersect"
        | "except" | "window" => Some(1),
        "limit" if engine != Engine::Oracle => Some(1),
        // UPDATE … SET, not a SET inside a statement's other words.
        "set" => Some(1),
        "group" if prev != Some("within") && at(1) == Some("by") => Some(2),
        "order" if at(1) == Some("by") => Some(2),
        "for" if matches!(at(1), Some("update" | "share" | "no")) => Some(1),
        "join" if !prev.is_some_and(|p| JOINERS.contains(&p)) => Some(1),
        j if JOINERS.contains(&j) && !prev.is_some_and(|p| JOINERS.contains(&p)) => {
            // "left join", "left outer join", "natural left join".
            (1..=3).find(|&k| at(k) == Some("join")).map(|k| k + 1)
        }
        "straight_join" if engine == Engine::MySql => Some(1),
        "on" if engine == Engine::Postgres && at(1) == Some("conflict") => Some(2),
        "on" if engine == Engine::MySql && at(1) == Some("duplicate") => Some(2),
        "minus" | "model" if engine == Engine::Oracle => Some(1),
        "connect" if engine == Engine::Oracle && at(1) == Some("by") => Some(2),
        "start" if engine == Engine::Oracle && at(1) == Some("with") => Some(2),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Whole recent queries
// ---------------------------------------------------------------------------

/// [`crate::History::recent_matching`] over a pool's rows, which are newest
/// first.
pub(crate) fn recent_matching(rows: &[Row], typed: &str, limit: usize) -> Vec<RecentQuery> {
    let typed = collapse(typed).0;
    let mut out: Vec<RecentQuery> = Vec::new();
    for r in rows {
        let Some((score, hits)) = match_row(r, &typed) else { continue };
        out.push(RecentQuery {
            sql: r.text.clone(),
            name: r.name.clone(),
            named_by: r.named_by.clone(),
            score,
            hits,
            last_run: r.last_run,
            run_count: r.run_count,
        });
    }
    // As ⌘Y Queries: best match first, then the most recently run.
    out.sort_by(|a, b| b.score.cmp(&a.score).then(b.last_run.cmp(&a.last_run)));
    out.truncate(limit);
    out
}

/// A row against the typed text, as the palette's Queries scope matches:
/// the name, else the SQL at half the score (no hits on the heading then).
fn match_row(r: &Row, typed: &str) -> Option<(i32, Vec<usize>)> {
    if typed.is_empty() {
        return Some((0, Vec::new()));
    }
    let (sql, map) = collapse(&r.text);
    match &r.name {
        Some(name) => {
            if let Some(m) = crate::fuzzy::fuzzy(typed, name) {
                return Some((m.score, m.hits));
            }
            crate::fuzzy::fuzzy(typed, &sql).map(|m| (m.score / 2, Vec::new()))
        }
        None => crate::fuzzy::fuzzy(typed, &sql).map(|m| (m.score, m.hits.iter().filter_map(|&h| map.get(h).copied()).collect())),
    }
}

/// `text` on one line with runs of whitespace as one space, and for each of
/// its chars the char index in `text` (hits map back to the SQL as written).
fn collapse(text: &str) -> (String, Vec<usize>) {
    let mut out = String::with_capacity(text.len());
    let mut map = Vec::with_capacity(text.len());
    let mut space = false;
    for (i, c) in text.trim().chars().enumerate() {
        if c.is_whitespace() {
            space = true;
            continue;
        }
        if space {
            out.push(' ');
            map.push(i - 1);
            space = false;
        }
        out.push(c);
        map.push(i);
    }
    // `trim` dropped leading whitespace: shift to indices in `text`.
    let lead = text.chars().take_while(|c| c.is_whitespace()).count();
    if lead > 0 {
        for m in &mut map {
            *m += lead;
        }
    }
    (out, map)
}

#[cfg(test)]
mod tests;
