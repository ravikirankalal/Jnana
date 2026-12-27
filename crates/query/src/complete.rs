//! SQL completions: keywords, schemas and tables from the connection's schema
//! snapshot, and columns of the tables the statement names (fetched on first
//! use and cached per tab). Tables the connection's queries use most
//! (`History::often_used_tables`, runs of the last 90 days and imported
//! statements) rank first, "table · often used" (phase 11d, board
//! ConnImported).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use anyhow::Result;
use gpui_kit::component::input::{CompletionProvider, Rope, RopeExt as _};
use gpui_kit::{App, Task, WeakEntity, Window};
use jnana_connections::ConnectionRegistry;
use jnana_db::sql::{TokenKind, completion_keywords, statement_at};
use jnana_db::history::{History, OftenUsed};
use jnana_db::{ColumnInfo, DbObject, Engine, MetaRequest, MetaSlot};
use lsp_types::{CompletionContext, CompletionTriggerKind, CompletionItem, CompletionItemKind, CompletionResponse, CompletionTextEdit, TextEdit};

use crate::spot::{Clause, Spot};
use crate::tab::QueryTab;

/// Most items one request returns.
const MAX_ITEMS: usize = 300;

/// Columns by lower-cased `(schema, table)`.
pub type ColumnCache = Rc<RefCell<HashMap<(String, String), Rc<Vec<ColumnInfo>>>>>;

/// The days of runs "often used" counts, as the sidebar's section.
const OFTEN_USED_DAYS: u32 = 90;
/// Often used tables read per connection.
const OFTEN_USED_LIMIT: usize = 20;

/// The connection's often used tables, read off the UI thread and kept
/// until History changes (its change counter) or the connection does.
#[derive(Default)]
struct OftenUsedCache {
    connection: Option<uuid::Uuid>,
    /// History's change counter when read.
    version: u64,
    tables: Rc<Vec<OftenUsed>>,
    /// A read is under way (one at a time).
    reading: bool,
}

pub struct SqlCompletions {
    tab: WeakEntity<QueryTab>,
    columns: ColumnCache,
    often: Rc<RefCell<OftenUsedCache>>,
    /// History's often used columns per lower-cased table, with History's
    /// change counter and connection they were read at.
    column_uses: Rc<RefCell<ColumnUsesCache>>,
    /// The connection `columns` were fetched from: a tab moved to another
    /// connection starts afresh, and a late fetch for the old one is dropped.
    columns_for: Rc<std::cell::Cell<Option<uuid::Uuid>>>,
    /// The tab's latest-wins slot on the metadata lane.
    slot: MetaSlot,
}

impl SqlCompletions {
    /// The columns fetched so far.
    pub(crate) fn columns(&self) -> ColumnCache {
        self.columns.clone()
    }

    pub fn new(tab: WeakEntity<QueryTab>) -> Self {
        Self { tab, columns: Rc::default(), often: Rc::default(), column_uses: Rc::default(), columns_for: Rc::default(), slot: MetaSlot::new() }
    }

    /// Drops what was read from History (often used tables and columns), so
    /// a cleared history is not ranked from until it is read again.
    pub(crate) fn forget_history(&self) {
        *self.often.borrow_mut() = OftenUsedCache::default();
        *self.column_uses.borrow_mut() = ColumnUsesCache::default();
    }
}

/// How this request gets the often used tables: at once from the cache, or
/// when the first read for this connection ends.
enum OftenUsedRead {
    Ready(Rc<Vec<OftenUsed>>),
    Wait(tokio::sync::oneshot::Receiver<Rc<Vec<OftenUsed>>>),
}

impl SqlCompletions {
    /// The cached tables for `connection`. A stale cache is used as is while
    /// a fresh read runs for the next request; with nothing kept for this
    /// connection the request waits for the read. The read fills the cache
    /// even when the request that started it is gone.
    fn often_used(&self, connection: Option<uuid::Uuid>, cx: &mut App) -> OftenUsedRead {
        let none = || OftenUsedRead::Ready(Rc::default());
        let Some(connection) = connection else { return none() };
        let Some(history) = jnana_connections::StatementLog::global(cx).read(cx).history() else { return none() };
        let version = *history.changes().borrow();
        let mut cache = self.often.borrow_mut();
        let same = cache.connection == Some(connection);
        if same && (cache.version == version || cache.reading) {
            return OftenUsedRead::Ready(cache.tables.clone());
        }
        let kept = if same { cache.tables.clone() } else { Rc::default() };
        let kept_version = cache.version;
        *cache = OftenUsedCache { connection: Some(connection), version: kept_version, tables: kept.clone(), reading: true };
        drop(cache);
        let (tx, rx) = tokio::sync::oneshot::channel();
        let read = read_often_used(history, connection, cx);
        let often = self.often.clone();
        cx.spawn(async move |_| {
            let tables = Rc::new(read.await);
            {
                let mut cache = often.borrow_mut();
                if cache.connection == Some(connection) {
                    *cache = OftenUsedCache { connection: Some(connection), version, tables: tables.clone(), reading: false };
                }
            }
            _ = tx.send(tables);
        })
        .detach();
        if same { OftenUsedRead::Ready(kept) } else { OftenUsedRead::Wait(rx) }
    }
}

/// Often used columns per lower-cased table, read for one connection at
/// one History change counter.
#[derive(Default)]
struct ColumnUsesCache {
    connection: Option<uuid::Uuid>,
    version: u64,
    tables: HashMap<String, Vec<(String, u32)>>,
}

/// Often used columns read per table.
const OFTEN_USED_COLUMNS: usize = 30;

fn read_often_used(history: Arc<History>, connection: uuid::Uuid, cx: &mut App) -> Task<Vec<OftenUsed>> {
    cx.background_executor().spawn(async move {
        history.often_used_tables(connection, OFTEN_USED_DAYS, OFTEN_USED_LIMIT).unwrap_or_default()
    })
}

/// What is being completed: the word before the cursor, and the name before
/// a dot, if any (`public.cu` → qualifier `public`, prefix `cu`).
#[derive(Debug, PartialEq, Eq)]
pub struct Site {
    /// Byte offset where the prefix starts; the completion replaces from here.
    pub start: usize,
    pub qualifier: Option<String>,
    pub prefix: String,
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$' || c == '#'
}

pub fn site(text: &str, offset: usize) -> Site {
    let before = &text[..offset.min(text.len())];
    let start = before.char_indices().rev().take_while(|(_, c)| is_word(*c)).last().map_or(before.len(), |(i, _)| i);
    let prefix = before[start..].to_string();
    let qualifier = before[..start].strip_suffix('.').map(|q| {
        let q_start = q.char_indices().rev().take_while(|(_, c)| is_word(*c) || *c == '"' || *c == '`').last().map_or(q.len(), |(i, _)| i);
        q[q_start..].trim_matches(|c| c == '"' || c == '`').to_string()
    });
    Site { start, qualifier: qualifier.filter(|q| !q.is_empty()), prefix }
}

/// A table the statement names, with its alias.
#[derive(Debug, PartialEq, Eq, Clone)]
pub struct TableRef {
    pub schema: Option<String>,
    pub table: String,
    pub alias: Option<String>,
}

/// Tables after FROM, JOIN, UPDATE and INTO, with `AS alias` or a bare alias.
pub fn referenced_tables(stmt: &str) -> Vec<TableRef> {
    let tokens: Vec<_> = crate::logic::tokenize_unknown(stmt)
        .into_iter()
        .filter(|t| !matches!(t.kind, TokenKind::Whitespace | TokenKind::Comment))
        .collect();
    let text = |i: usize| stmt[tokens[i].start..tokens[i].end].to_string();
    let is_name = |i: usize| i < tokens.len() && matches!(tokens[i].kind, TokenKind::Ident | TokenKind::QuotedIdent | TokenKind::Function);
    let unquote = |s: String| s.trim_matches(|c| c == '"' || c == '`').to_string();
    let mut out = Vec::new();
    // Inside a FROM clause, `a, b` lists more tables.
    let mut in_from = false;
    let mut i = 0;
    while i < tokens.len() {
        if tokens[i].kind == TokenKind::Keyword {
            match text(i).to_ascii_uppercase().as_str() {
                "FROM" | "JOIN" => in_from = true,
                "WHERE" | "GROUP" | "ORDER" | "HAVING" | "LIMIT" | "UNION" | "EXCEPT" | "INTERSECT" | "SET"
                | "VALUES" | "RETURNING" | "WINDOW" | "FETCH" | "OFFSET" | "SELECT" => in_from = false,
                _ => {}
            }
        }
        let after_table_kw = tokens[i].kind == TokenKind::Keyword
            && matches!(text(i).to_ascii_uppercase().as_str(), "FROM" | "JOIN" | "UPDATE" | "INTO");
        // `FROM a, b`
        let after_comma = in_from && text(i) == ",";
        if (after_table_kw || after_comma) && is_name(i + 1) {
            let mut parts = vec![unquote(text(i + 1))];
            let mut j = i + 2;
            while j + 1 < tokens.len() && text(j) == "." && is_name(j + 1) {
                parts.push(unquote(text(j + 1)));
                j += 2;
            }
            if j < tokens.len() && tokens[j].kind == TokenKind::Keyword && text(j).eq_ignore_ascii_case("AS") {
                j += 1;
            }
            let alias = is_name(j).then(|| unquote(text(j)));
            let table = parts.pop().unwrap_or_default();
            let schema = parts.pop();
            out.push(TableRef { schema, table, alias });
            i = j;
            continue;
        }
        i += 1;
    }
    out
}

fn matches_prefix(candidate: &str, prefix: &str) -> bool {
    candidate.len() >= prefix.len()
        && candidate.is_char_boundary(prefix.len())
        && candidate[..prefix.len()].eq_ignore_ascii_case(prefix)
}

/// Identifiers are inserted as written by the server, quoted only when the
/// engine needs it (MySQL never needs backticks for ordinary names).
fn insert_ident(name: &str, engine: Option<Engine>) -> String {
    match engine {
        Some(engine) => engine.dialect().completion_ident(name),
        // No engine: no dialect-specific quoting.
        None => name.to_string(),
    }
}

struct Candidate {
    label: String,
    insert: String,
    kind: CompletionItemKind,
    detail: Option<String>,
    rank: u8,
    /// A table's schema, to match it with History's often used tables.
    schema: Option<String>,
    /// Uses counted by `often_used_tables`; 0 for everything else.
    uses: u64,
}

/// Ranks of the list, first to last.
const RANK_OFTEN_USED: u8 = 0;
const RANK_COLUMN: u8 = 1;
const RANK_TABLE: u8 = 2;
const RANK_SCHEMA: u8 = 3;
const RANK_KEYWORD: u8 = 4;

/// Whether `often` names the table `(schema, name)`: by name, and by schema
/// when History knows it (an unqualified statement's table has none).
fn is_often_used(often: &OftenUsed, schema: Option<&str>, name: &str) -> bool {
    often.table.eq_ignore_ascii_case(name)
        && match (&often.schema, schema) {
            (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
            _ => true,
        }
}

/// Moves the tables History counts as often used to the top, labelled
/// "table · often used" (their kind, then "often used"). Without a schema
/// snapshot (`with_snapshot` false) the often used tables are offered
/// themselves; with one, only tables it has (a dropped table is not).
fn mark_often_used(candidates: &mut Vec<Candidate>, often: &[OftenUsed], qualifier: Option<&str>, with_snapshot: bool, engine: Option<Engine>) {
    if often.is_empty() {
        return;
    }
    for c in candidates.iter_mut().filter(|c| c.rank == RANK_TABLE) {
        let Some(hit) = often.iter().find(|o| is_often_used(o, c.schema.as_deref(), &c.label)) else { continue };
        let kind = c.detail.as_deref().and_then(|d| d.split(" in ").next()).unwrap_or("table").to_string();
        c.rank = RANK_OFTEN_USED;
        c.uses = hit.uses;
        c.detail = Some(format!("{kind} · often used"));
    }
    if !with_snapshot {
        for o in often {
            if qualifier.is_some_and(|q| o.schema.as_deref().is_none_or(|s| !s.eq_ignore_ascii_case(q))) {
                continue;
            }
            candidates.push(Candidate {
                label: o.table.clone(),
                insert: insert_ident(&o.table, engine),
                kind: CompletionItemKind::STRUCT,
                detail: Some("table · often used".into()),
                rank: RANK_OFTEN_USED,
                schema: o.schema.clone(),
                uses: o.uses,
            });
        }
    }
}

/// The list's order: rank, then most used, then by name.
fn sort_candidates(candidates: &mut [Candidate]) {
    candidates.sort_by(|a, b| a.rank.cmp(&b.rank).then_with(|| b.uses.cmp(&a.uses)).then_with(|| a.label.to_lowercase().cmp(&b.label.to_lowercase())));
}

/// What Words are chosen from: the connection's objects, the columns known
/// for them, and History's often used tables. Pure, so the editor's
/// suggestions and the suggestion eval share it.
pub struct WordSource<'a> {
    pub engine: Option<Engine>,
    /// The connection's objects; `None` while no snapshot is loaded.
    pub objects: Option<&'a [DbObject]>,
    /// Columns known, by lower-cased `(schema, table)`.
    pub columns: &'a HashMap<(String, String), Rc<Vec<ColumnInfo>>>,
    pub often: &'a [OftenUsed],
    /// History's often used columns (`History::often_used_columns`), by
    /// lower-cased table name, most used first.
    pub column_uses: &'a HashMap<String, Vec<(String, u32)>>,
}

/// One word to offer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WordItem {
    pub label: String,
    /// What goes in, replacing the typed prefix.
    pub insert: String,
    pub kind: CompletionItemKind,
    pub detail: Option<String>,
}

/// The statement around `offset` in `source`, as a range.
fn statement_range(source: &str, offset: usize, engine: Option<Engine>) -> std::ops::Range<usize> {
    match engine {
        Some(engine) => statement_at(source, offset, engine),
        None => jnana_db::sql::statement_at_by(source, offset, &jnana_db::sql::LexRules::STANDARD),
    }
    .filter(|r| r.start <= offset)
    // Never past the word being completed: `stmt.start..site.start` slices
    // stay in order (a comment-only buffer has no statement at all).
    .map_or_else(
        || {
            let start = site(source, offset).start.min(offset);
            start..offset
        },
        |r| r.start.min(site(source, offset).start)..r.end.max(offset),
    )
}

/// Where the word at `offset` goes: after `x.` a column; else read from
/// the statement before the word.
fn spot_at(source: &str, offset: usize, engine: Option<Engine>) -> (Spot, Clause) {
    let site = site(source, offset);
    let stmt = statement_range(source, offset, engine);
    let (spot, clause) = crate::spot::spot(&source[stmt.start..offset], site.start.saturating_sub(stmt.start), engine);
    if site.qualifier.is_some() { (Spot::Column, clause) } else { (spot, clause) }
}

/// Whether the next word at `offset` is all but certain (see
/// [`crate::spot::next_is_known`]), so Words are asked for after a space.
pub fn next_is_known(source: &str, offset: usize, engine: Option<Engine>) -> bool {
    let (spot, clause) = spot_at(source, offset, engine);
    crate::spot::next_is_known(spot, clause)
}

/// Whether the word before `offset` is a whole keyword where it stands
/// (`from`, `where`, `by`; not `or` where `order` fits too), so the next
/// word is what to suggest.
pub fn completes_keyword(source: &str, offset: usize, engine: Option<Engine>) -> bool {
    let site = site(source, offset);
    if site.prefix.is_empty() || site.qualifier.is_some() || offset < source.len() && source[offset..].starts_with(is_word) {
        return false;
    }
    let (spot, clause) = spot_at(source, offset, engine);
    let Some(list) = crate::spot::keywords(spot, clause, engine) else { return false };
    let p = site.prefix.to_ascii_uppercase();
    list.contains(&p.as_str()) && !list.iter().any(|k| k.len() > p.len() && k.starts_with(p.as_str()))
}

/// Names written before a dot in `stmt` (`o` in `o.id`), lower-cased.
fn qualifiers(stmt: &str, engine: Option<Engine>) -> std::collections::HashSet<String> {
    let tokens = match engine {
        Some(engine) => jnana_db::sql::tokenize(stmt, engine),
        None => crate::logic::tokenize_unknown(stmt),
    };
    // A name token directly followed by a `.` token (never inside a string
    // or a comment, which are tokens of their own).
    tokens
        .windows(2)
        .filter(|w| {
            matches!(w[0].kind, TokenKind::Ident | TokenKind::QuotedIdent | TokenKind::Keyword | TokenKind::Function | TokenKind::Type)
                && w[0].end == w[1].start
                && stmt.get(w[1].start..w[1].end) == Some(".")
        })
        .filter_map(|w| stmt.get(w[0].start..w[0].end))
        .map(|name| name.trim_matches(|c| c == '"' || c == '`').to_lowercase())
        .collect()
}

/// The alias the statement already uses for the table just named at
/// `offset` (`select o.id from orders |` → `o`): the initials of that table,
/// written before a dot elsewhere in the statement and not yet defined.
pub fn pending_alias(source: &str, offset: usize, engine: Option<Engine>) -> Option<String> {
    let (spot, clause) = spot_at(source, offset, engine);
    if spot != Spot::AfterTable || clause == Clause::Update || !site(source, offset).prefix.is_empty() {
        return None;
    }
    let stmt = statement_range(source, offset, engine);
    let refs = referenced_tables(&source[stmt.start..offset]);
    let last = refs.last().filter(|r| r.alias.is_none())?;
    let alias = crate::spot::initials(&last.table);
    let taken = refs.iter().any(|r| r.alias.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(&alias)) || r.table.eq_ignore_ascii_case(&alias));
    (!alias.is_empty() && !taken && qualifiers(&source[stmt.clone()], engine).contains(&alias)).then_some(alias)
}

/// Whether `offset` follows `UPDATE t ` (SET comes next).
pub fn update_table(source: &str, offset: usize, engine: Option<Engine>) -> bool {
    spot_at(source, offset, engine) == (Spot::AfterTable, Clause::Update)
}

/// Whether the word before `offset` is a whole known name: a table, a
/// column of a known table, or an alias of the statement, that no other
/// such name extends, followed by a place that says what comes next.
pub fn completes_name(
    source: &str,
    offset: usize,
    engine: Option<Engine>,
    objects: Option<&[DbObject]>,
    columns: &HashMap<(String, String), Rc<Vec<ColumnInfo>>>,
) -> bool {
    let site = site(source, offset);
    if site.prefix.is_empty() || offset < source.len() && source[offset..].starts_with(is_word) {
        return false;
    }
    let p = site.prefix.to_lowercase();
    let stmt = statement_range(source, offset, engine);
    let refs = referenced_tables(&source[stmt.start..site.start]);
    let names = objects
        .unwrap_or_default()
        .iter()
        .map(|o| o.name.to_lowercase())
        .chain(columns.values().flat_map(|cols| cols.iter().map(|c| c.name.to_lowercase())))
        .chain(refs.iter().filter_map(|r| r.alias.as_ref().map(|a| a.to_lowercase())));
    let (mut whole, mut longer) = (false, false);
    for n in names {
        whole |= n == p;
        longer |= n.len() > p.len() && n.starts_with(&p);
    }
    if !whole || longer {
        return false;
    }
    let spaced = format!("{} {}", &source[..offset], &source[offset..]);
    matches!(spot_at(&spaced, offset + 1, engine).0, Spot::AfterTable | Spot::AfterExpr | Spot::AfterItem | Spot::AfterOrderItem)
}

/// Whether Words are worth asking for after a space at `offset`: where
/// the statement says what kind of word comes (not an alias, a value or an
/// unknown place).
pub fn words_after_space(source: &str, offset: usize, engine: Option<Engine>) -> bool {
    !matches!(spot_at(source, offset, engine).0, Spot::Start | Spot::Alias | Spot::Other)
}

/// Often used tables taken for columns when the statement names none yet
/// (a select list typed before its FROM).
const GUESSED_TABLES: usize = 3;
/// A schema this small has all its tables' columns guessed when nothing is
/// used yet (a cold start).
const SMALL_SCHEMA: usize = 12;

/// The tables whose columns the word at `offset` may need, as `(schema,
/// table)`: after `x.`, the table or alias `x` (or, with no such table
/// yet, the tables whose initials are `x`); otherwise every table the
/// statement names, or with none named yet where a column goes, the most
/// often used tables. Resolved to a schema as written, else by the objects.
pub fn column_tables(
    source: &str,
    offset: usize,
    engine: Option<Engine>,
    objects: Option<&[DbObject]>,
    often: &[OftenUsed],
) -> Vec<(String, String)> {
    let site = site(source, offset);
    let stmt = statement_range(source, offset, engine);
    let refs = referenced_tables(&source[stmt]);
    let resolve = |r: &TableRef| -> Option<(String, String)> {
        match &r.schema {
            Some(s) => Some((s.clone(), r.table.clone())),
            None => objects?.iter().find(|o| o.name.eq_ignore_ascii_case(&r.table)).map(|o| (o.schema.clone(), o.name.clone())),
        }
    };
    let by_often = |mut found: Vec<&DbObject>| -> Vec<(String, String)> {
        found.sort_by_key(|o| std::cmp::Reverse(often.iter().find(|u| is_often_used(u, Some(&o.schema), &o.name)).map_or(0, |u| u.uses)));
        found.into_iter().map(|o| (o.schema.clone(), o.name.clone())).collect()
    };
    match &site.qualifier {
        Some(q) => {
            let named: Vec<_> = refs
                .iter()
                .filter(|r| r.alias.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(q)) || r.table.eq_ignore_ascii_case(q))
                .filter_map(resolve)
                .collect();
            if !named.is_empty() || objects.is_some_and(|o| o.iter().any(|o| o.schema.eq_ignore_ascii_case(q))) {
                return named;
            }
            // An alias the statement defines later: `select c.` … `from customers c`.
            let q = q.to_lowercase();
            by_often(objects.unwrap_or_default().iter().filter(|o| crate::spot::initials(&o.name) == q).collect())
        }
        None if !refs.is_empty() => refs.iter().filter_map(resolve).collect(),
        None => {
            if spot_at(source, offset, engine).0 != Spot::Column {
                return Vec::new();
            }
            let mut tables: Vec<(String, String)> = Vec::new();
            // Nothing used yet: a small schema's tables, all of them.
            if often.is_empty() && objects.is_some_and(|o| o.len() <= SMALL_SCHEMA) {
                // Tables before views, the biggest first: the likeliest to be queried.
                let mut all: Vec<&DbObject> = objects.unwrap_or_default().iter().collect();
                all.sort_by_key(|o| (o.kind != jnana_db::ObjectKind::Table, std::cmp::Reverse(o.row_estimate.unwrap_or(0))));
                return all.into_iter().map(|o| (o.schema.clone(), o.name.clone())).collect();
            }
            for u in often {
                if let Some(o) = objects.unwrap_or_default().iter().find(|o| is_often_used(u, Some(&o.schema), &o.name)) {
                    tables.push((o.schema.clone(), o.name.clone()));
                }
                if tables.len() == GUESSED_TABLES {
                    break;
                }
            }
            tables
        }
    }
}

/// Whether `before` ends inside a string literal (read with the lexer, so a
/// quote in a comment does not count).
fn in_string(before: &str, engine: Option<Engine>) -> bool {
    let tokens = match engine {
        Some(engine) => jnana_db::sql::tokenize(before, engine),
        None => crate::logic::tokenize_unknown(before),
    };
    tokens.last().is_some_and(|t| {
        let text = &before[t.start..t.end];
        t.kind == TokenKind::String && t.end == before.len() && {
            // Closed when it ends on a quote that is not an escaped pair's half.
            let body = text.trim_start_matches(|c: char| c.is_ascii_alphabetic());
            let quotes = body.chars().filter(|c| *c == '\'').count();
            !(body.len() >= 2 && body.ends_with('\'') && quotes % 2 == 0)
        }
    })
}

/// The kind of each built-in word: keyword, function or type.
fn builtin_kind(word: &str) -> TokenKind {
    static KINDS: std::sync::OnceLock<HashMap<&'static str, TokenKind>> = std::sync::OnceLock::new();
    KINDS
        .get_or_init(|| {
            completion_keywords()
                .map(|k| {
                    // A function is one only before `(`: read it in a call.
                    let call = jnana_db::sql::tokenize(&format!("{k}("), Engine::Postgres).first().map(|t| t.kind);
                    let alone = jnana_db::sql::tokenize(k, Engine::Postgres).first().map_or(TokenKind::Keyword, |t| t.kind);
                    (k, if call == Some(TokenKind::Function) { TokenKind::Function } else { alone })
                })
                .collect()
        })
        .get(word)
        .copied()
        .unwrap_or(TokenKind::Keyword)
}

/// Join conditions for the table just joined, from the names of the
/// tables' columns (`orders.customer_id` and `customers.id`): after `ON`.
fn join_conditions(refs: &[TableRef], columns: &dyn Fn(&TableRef) -> Option<Rc<Vec<ColumnInfo>>>, engine: Option<Engine>) -> Vec<String> {
    let Some((joined, earlier)) = refs.split_last() else { return Vec::new() };
    // Names as SQL wants them written (`"Order rows"` keeps its quotes).
    let name = |r: &TableRef| insert_ident(r.alias.as_deref().unwrap_or(&r.table), engine);
    let has = |r: &TableRef, col: &str| columns(r).is_some_and(|cols| cols.iter().any(|c| c.name.eq_ignore_ascii_case(col)));
    let col_name = |r: &TableRef, col: &str| {
        insert_ident(
            &columns(r).and_then(|cols| cols.iter().find(|c| c.name.eq_ignore_ascii_case(col)).map(|c| c.name.clone())).unwrap_or_else(|| col.to_string()),
            engine,
        )
    };
    let mut out = Vec::new();
    for e in earlier.iter().rev() {
        let (j, en) = (name(joined), name(e));
        // `e.<joined>_id = joined.id`, written with the joined table first.
        let fk = format!("{}_id", crate::spot::singular(&joined.table));
        if has(e, &fk) && has(joined, "id") {
            out.push(format!("{j}.{} = {en}.{}", col_name(joined, "id"), col_name(e, &fk)));
        }
        let fk = format!("{}_id", crate::spot::singular(&e.table));
        if has(joined, &fk) && has(e, "id") {
            out.push(format!("{j}.{} = {en}.{}", col_name(joined, &fk), col_name(e, "id")));
        }
    }
    out
}

/// The names (identifiers, lower-cased) in `before`, the statement up to
/// the word being typed: all of them, and those since the clause's last
/// keyword (SELECT, WHERE, ON, AND, SET, BY, …).
fn used_names(before: &str, engine: Option<Engine>) -> (std::collections::HashSet<String>, std::collections::HashSet<String>) {
    let tokens = match engine {
        Some(engine) => jnana_db::sql::tokenize(before, engine),
        None => crate::logic::tokenize_unknown(before),
    };
    let mut all = std::collections::HashSet::new();
    let mut clause = std::collections::HashSet::new();
    for t in tokens {
        let text = &before[t.start..t.end];
        match t.kind {
            TokenKind::Ident | TokenKind::QuotedIdent => {
                let name = text.trim_matches(|c| c == '"' || c == '`').to_lowercase();
                all.insert(name.clone());
                clause.insert(name);
            }
            TokenKind::Keyword
                if matches!(
                    text.to_ascii_uppercase().as_str(),
                    "SELECT" | "WHERE" | "ON" | "AND" | "OR" | "SET" | "BY" | "HAVING" | "FROM" | "JOIN"
                ) =>
            {
                clause.clear();
            }
            _ => {}
        }
    }
    (all, clause)
}

/// The words for the word at `offset` in `source`, best first: what fits
/// where the caret is (see [`crate::spot`]).
pub fn word_items(source: &str, offset: usize, src: &WordSource) -> Vec<WordItem> {
    let engine = src.engine;
    let site = site(source, offset);
    let stmt = statement_range(source, offset, engine);
    let refs = referenced_tables(&source[stmt.clone()]);
    // Inside a string literal: no words.
    if in_string(&source[stmt.start..site.start], engine) {
        return Vec::new();
    }
    let (mut spot, clause) = spot_at(source, offset, engine);
    // A table's initials right after it: its alias being typed.
    if spot == Spot::AfterTable
        && clause == Clause::From
        && !site.prefix.is_empty()
        && referenced_tables(&source[stmt.start..site.start])
            .last()
            .is_some_and(|r| r.alias.is_none() && crate::spot::initials(&r.table).starts_with(&site.prefix.to_lowercase()))
    {
        spot = Spot::Alias;
    }
    // A whole alias or table typed where a column goes: a dot comes next.
    if spot == Spot::Column
        && site.qualifier.is_none()
        && refs.iter().any(|r| r.alias.as_deref().is_some_and(|a| a.eq_ignore_ascii_case(&site.prefix)))
    {
        return Vec::new();
    }
    let mut wanted = column_tables(source, offset, engine, src.objects, src.often);
    let columns_of = |s: &str, t: &str| src.columns.get(&(s.to_lowercase(), t.to_lowercase())).cloned();
    // Names the statement already uses: in all of it, and in this clause.
    let (used, clause_used) = used_names(&source[stmt.start..site.start], engine);
    let used_cols = |s: &str, t: &str| columns_of(s, t).map_or(0, |cols| cols.iter().filter(|c| used.contains(&c.name.to_lowercase())).count());
    // A column already used is less likely again in a select list, WHERE,
    // SET or an INSERT's columns; in GROUP BY and ORDER BY, the selected
    // ones are the likely ones.
    let demote_used = matches!(clause, Clause::Select | Clause::Where | Clause::Set | Clause::Other);
    let boost_used = matches!(clause, Clause::GroupBy | Clause::OrderBy);
    // History's often used columns lead after SET, WHERE / AND, `x.` and
    // in a select list's first column.
    let rank_by_history = site.qualifier.is_some()
        || matches!(clause, Clause::Set | Clause::Where)
        || clause == Clause::Select && clause_used.is_empty();
    let history_uses = |t: &str, name: &str| -> u64 {
        if !rank_by_history {
            return 0;
        }
        src.column_uses
            .get(&t.to_lowercase())
            .and_then(|cols| cols.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)))
            .map_or(0, |(_, n)| 50_000 + u64::from((*n).min(4000)) * 10)
    };
    if refs.is_empty() {
        // Tables guessed before FROM: those with the columns already typed first.
        wanted.sort_by_key(|(s, t)| std::cmp::Reverse(used_cols(s, t)));
    }
    // After `on x.` (or `= y.`), the key that joins: `<other's singular>_id`,
    // then the primary key.
    let join_key = |t: &str, c: &ColumnInfo| -> u64 {
        if clause != Clause::On || site.qualifier.is_none() {
            return 0;
        }
        let fk = refs.iter().any(|r| !r.table.eq_ignore_ascii_case(t) && c.name.eq_ignore_ascii_case(&format!("{}_id", crate::spot::singular(&r.table))));
        if fk { 400_000 } else if c.primary_key { 300_000 } else { 0 }
    };
    let mut candidates = Vec::new();
    if let Some(alias) = pending_alias(source, offset, engine) {
        candidates.push(Candidate {
            label: alias.clone(),
            insert: alias,
            kind: CompletionItemKind::VARIABLE,
            detail: Some("alias used".into()),
            rank: RANK_OFTEN_USED,
            schema: None,
            uses: u64::MAX,
        });
    }
    let columns_fit = matches!(spot, Spot::Column | Spot::Other);
    if columns_fit {
        // In the tables' order (the statement's, or the most used first),
        // then each table's own order.
        for (ti, (s, t)) in wanted.iter().enumerate() {
            if let Some(cols) = columns_of(s, t) {
                for (ci, c) in cols.iter().enumerate() {
                    candidates.push(Candidate {
                        label: c.name.clone(),
                        insert: insert_ident(&c.name, engine),
                        kind: CompletionItemKind::FIELD,
                        detail: Some(format!("{} · {t}", c.data_type)),
                        rank: RANK_COLUMN,
                        schema: None,
                        // A key is rarely what SET changes; a column already
                        // used here is less likely again.
                        uses: 1_000_000u64.saturating_sub(
                            ti as u64 * 1000
                                + ci as u64
                                + if matches!(clause, Clause::Set | Clause::Other) && c.primary_key { 500 } else { 0 }
                                + if demote_used && used.contains(&c.name.to_lowercase()) { 100_000 } else { 0 },
                        )
                            + if boost_used && used.contains(&c.name.to_lowercase()) { 500_000 } else { 0 }
                            + history_uses(t, &c.name)
                            + join_key(t, c),
                    });
                }
            }
        }
    }
    if spot == Spot::Column && site.qualifier.is_none() {
        // Aliases, then the join condition right after ON.
        for r in &refs {
            if let Some(a) = &r.alias {
                candidates.push(Candidate {
                    label: a.clone(),
                    insert: insert_ident(a, engine),
                    kind: CompletionItemKind::VARIABLE,
                    detail: Some(format!("alias of {}", r.table)),
                    rank: RANK_COLUMN,
                    schema: None,
                    // After `c.id = `, the other table's alias.
                    uses: if clause_used.contains(&a.to_lowercase()) { 900_000 } else { 2_000_000 },
                });
            }
        }
        let after_on = clause == Clause::On && source[stmt.start..site.start].trim_end().to_ascii_lowercase().ends_with("on");
        if after_on {
            let cols = |r: &TableRef| {
                let resolved = match &r.schema {
                    Some(s) => Some((s.clone(), r.table.clone())),
                    None => src.objects?.iter().find(|o| o.name.eq_ignore_ascii_case(&r.table)).map(|o| (o.schema.clone(), o.name.clone())),
                }?;
                columns_of(&resolved.0, &resolved.1)
            };
            // Only the tables named up to this ON: a later join is not in scope.
            let visible = referenced_tables(&source[stmt.start..site.start]);
            for (i, cond) in join_conditions(&visible, &cols, engine).into_iter().enumerate() {
                candidates.push(Candidate {
                    label: cond.clone(),
                    insert: cond,
                    kind: CompletionItemKind::SNIPPET,
                    detail: Some("join condition".into()),
                    rank: RANK_OFTEN_USED,
                    schema: None,
                    uses: 100 - i as u64,
                });
            }
        }
    }
    let tables_fit = matches!(spot, Spot::Table | Spot::Column | Spot::Other);
    match &site.qualifier {
        Some(q) => {
            // `schema.` → its tables.
            for o in src.objects.unwrap_or_default().iter().filter(|o| o.schema.eq_ignore_ascii_case(q)) {
                candidates.push(Candidate {
                    label: o.name.clone(),
                    insert: insert_ident(&o.name, engine),
                    kind: CompletionItemKind::STRUCT,
                    detail: Some(o.kind.label().to_string()),
                    rank: RANK_TABLE,
                    schema: Some(o.schema.clone()),
                    uses: 0,
                });
            }
        }
        None => {
            if let Some(objects) = src.objects.filter(|_| tables_fit) {
                let mut schemas: Vec<&str> = objects.iter().map(|o| o.schema.as_str()).collect();
                schemas.sort_unstable();
                schemas.dedup();
                // A schema starts a table's name, not a column's; and only
                // while one is typed, and only where there is more than one
                // (MariaDB's lone `shop` is no word to offer after FROM).
                if spot == Spot::Column || site.prefix.is_empty() || schemas.len() < 2 {
                    schemas.clear();
                }
                for s in schemas {
                    candidates.push(Candidate {
                        label: s.to_string(),
                        insert: insert_ident(s, engine),
                        kind: CompletionItemKind::MODULE,
                        detail: Some("schema".into()),
                        rank: RANK_SCHEMA,
                        schema: None,
                        uses: 0,
                    });
                }
                for o in objects {
                    // After FROM: tables with the columns (or the aliases'
                    // initials) the select list already names come first.
                    let fit = if spot == Spot::Table {
                        let initials = crate::spot::initials(&o.name);
                        used_cols(&o.schema, &o.name) as u64 * 10 + used.contains(&initials) as u64 * 10
                    } else {
                        0
                    };
                    candidates.push(Candidate {
                        label: o.name.clone(),
                        insert: insert_ident(&o.name, engine),
                        kind: CompletionItemKind::STRUCT,
                        detail: Some(format!("{} in {}", o.kind.label(), o.schema)),
                        rank: RANK_TABLE,
                        schema: Some(o.schema.clone()),
                        uses: fit * 1_000_000,
                    });
                }
            }
            let fitting = crate::spot::keywords(spot, clause, engine);
            for kw in completion_keywords() {
                let kind = builtin_kind(kw);
                let order = match &fitting {
                    // Where a column goes: its functions and the listed keywords.
                    Some(list) if spot == Spot::Column => match kind {
                        TokenKind::Function => Some(0),
                        _ => list.iter().position(|k| *k == kw).map(|i| i as u64 + 1),
                    },
                    // A table being typed: keywords that start with the typed
                    // letters still show, after the tables (`from ord` → ORDER).
                    Some(list) if spot == Spot::Table && !site.prefix.is_empty() => {
                        Some(list.iter().position(|k| *k == kw).map_or(500, |i| i as u64))
                    }
                    Some(list) => list.iter().position(|k| *k == kw).map(|i| i as u64),
                    None => Some(0),
                };
                let Some(order) = order else { continue };
                candidates.push(Candidate {
                    label: kw.to_string(),
                    insert: kw.to_string(),
                    kind: CompletionItemKind::KEYWORD,
                    detail: None,
                    rank: RANK_KEYWORD,
                    schema: None,
                    uses: if fitting.is_some() { 1000 - order } else { 0 },
                });
            }
        }
    }
    // Without a snapshot History's tables stand in for it, but only where
    // a table fits (never ahead of UPDATE at a statement's start).
    mark_often_used(&mut candidates, src.often, site.qualifier.as_deref(), src.objects.is_some() || !tables_fit, engine);
    if spot == Spot::Column {
        // Where a column goes, tables come after columns and keywords.
        for c in candidates.iter_mut().filter(|c| c.kind == CompletionItemKind::STRUCT) {
            c.rank = RANK_KEYWORD + 1;
        }
    }
    candidates.retain(|c| matches_prefix(&c.label, &site.prefix));
    sort_candidates(&mut candidates);
    candidates.dedup_by(|a, b| a.rank == b.rank && a.label == b.label);
    candidates.truncate(MAX_ITEMS);
    candidates.into_iter().map(|c| WordItem { label: c.label, insert: c.insert, kind: c.kind, detail: c.detail }).collect()
}

impl CompletionProvider for SqlCompletions {
    fn completions(
        &self,
        text: &Rope,
        offset: usize,
        context: CompletionContext,
        _: &mut Window,
        cx: &mut App,
    ) -> Task<Result<CompletionResponse>> {
        let empty = || Task::ready(Ok(CompletionResponse::Array(Vec::new())));
        let Some(tab) = self.tab.upgrade() else { return empty() };
        let source = text.to_string();
        let site = site(&source, offset);
        // While typing, offer names only after two characters or a dot; an
        // explicit request (ShowCompletions) always lists.
        if context.trigger_kind != CompletionTriggerKind::INVOKED && site.qualifier.is_none() && site.prefix.chars().count() < 2 {
            return empty();
        }
        let connections = ConnectionRegistry::global(cx);
        let connection_id = tab.read(cx).connection(cx);
        let state = connections.read(cx);
        let engine = connection_id.and_then(|id| state.profile(id)).map(|p| p.engine);
        let schema = connection_id.and_then(|id| jnana_connections::SchemaCatalog::global(cx).read(cx).snapshot(id));
        let connection = connection_id.and_then(|id| state.connection(id));

        let cache = self.columns.clone();
        if self.columns_for.get() != connection_id {
            cache.borrow_mut().clear();
            self.columns_for.set(connection_id);
        }
        let columns_for = self.columns_for.clone();
        let slot = self.slot;
        let start_pos = text.offset_to_position(site.start);
        let end_pos = text.offset_to_position(offset);
        let often = self.often_used(connection_id, cx);
        let history = jnana_connections::StatementLog::global(cx).read(cx).history();
        let uses_cache = self.column_uses.clone();
        let executor = cx.background_executor().clone();

        cx.spawn(async move |_| {
            let often = match often {
                OftenUsedRead::Ready(tables) => tables,
                OftenUsedRead::Wait(rx) => rx.await.unwrap_or_default(),
            };
            // The tables whose columns may be needed (with the often used
            // tables known, for a select list typed before its FROM); one
            // request per table not fetched yet, `Now`, in this tab's slot.
            let wanted = column_tables(&source, offset, engine, schema.as_ref().map(|s| &s.objects[..]), &often);
            let wanted_tables = wanted.clone();
            let missing: Vec<(String, String)> =
                wanted.into_iter().filter(|k| !cache.borrow().contains_key(&(k.0.to_lowercase(), k.1.to_lowercase()))).collect();
            if let Some(conn) = connection.as_ref().filter(|_| !missing.is_empty()) {
                // One request per slot is kept (latest wins): the first table
                // takes the tab's slot, the others go unslotted so they are
                // not dropped by it.
                let tickets: Vec<_> = missing.into_iter().enumerate().map(|(i, (s, t))| {
                    let ticket = conn.list_columns(&s, &t, MetaRequest::now((i == 0).then_some(slot)));
                    ((s, t), ticket)
                }).collect();
                for ((s, t), ticket) in tickets {
                    if let Ok(cols) = ticket.await
                        && columns_for.get() == connection_id
                    {
                        cache.borrow_mut().insert((s.to_lowercase(), t.to_lowercase()), Rc::new((*cols).clone()));
                    }
                }
            }
            // History's often used columns of those tables, read off the UI
            // thread once per History change.
            if let (Some(history), Some(conn_id)) = (history, connection_id) {
                let version = *history.changes().borrow();
                {
                    let mut c = uses_cache.borrow_mut();
                    if c.connection != Some(conn_id) || c.version != version {
                        *c = ColumnUsesCache { connection: Some(conn_id), version, tables: HashMap::new() };
                    }
                }
                let unread: Vec<String> = wanted_tables
                    .iter()
                    .map(|(_, t)| t.to_lowercase())
                    .filter(|t| !uses_cache.borrow().tables.contains_key(t))
                    .collect();
                if !unread.is_empty() {
                    let read = executor.spawn(async move {
                        unread
                            .into_iter()
                            .map(|t| {
                                let cols = history.often_used_columns(conn_id, &t, OFTEN_USED_DAYS, OFTEN_USED_COLUMNS).unwrap_or_default();
                                (t, cols)
                            })
                            .collect::<Vec<_>>()
                    });
                    let read = read.await;
                    let mut c = uses_cache.borrow_mut();
                    if c.connection == Some(conn_id) && c.version == version {
                        c.tables.extend(read);
                    }
                }
            }
            let columns = cache.borrow();
            let uses = uses_cache.borrow();
            let src = WordSource {
                engine,
                objects: schema.as_ref().map(|s| &s.objects[..]),
                columns: &columns,
                often: &often,
                column_uses: &uses.tables,
            };
            let items = word_items(&source, offset, &src)
                .into_iter()
                .enumerate()
                .map(|(i, w)| CompletionItem {
                    label: w.label,
                    kind: Some(w.kind),
                    detail: w.detail,
                    sort_text: Some(format!("{i:04}")),
                    filter_text: None,
                    text_edit: Some(CompletionTextEdit::Edit(TextEdit {
                        range: lsp_types::Range { start: start_pos, end: end_pos },
                        new_text: w.insert,
                    })),
                    ..Default::default()
                })
                .collect();
            Ok(CompletionResponse::Array(items))
        })
    }

    fn is_completion_trigger(&self, _: usize, new_text: &str, _: &mut App) -> bool {
        new_text.chars().last().is_some_and(|c| is_word(c) || c == '.')
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sites() {
        assert_eq!(site("select na", 9), Site { start: 7, qualifier: None, prefix: "na".into() });
        assert_eq!(site("from public.cu", 14), Site { start: 12, qualifier: Some("public".into()), prefix: "cu".into() });
        assert_eq!(site("select o.", 9), Site { start: 9, qualifier: Some("o".into()), prefix: String::new() });
        assert_eq!(site("x \"My\".a", 8), Site { start: 7, qualifier: Some("My".into()), prefix: "a".into() });
        assert_eq!(site("select ", 7), Site { start: 7, qualifier: None, prefix: String::new() });
    }

    #[test]
    fn tables_and_aliases() {
        let refs = referenced_tables("select * from shop.orders o join customers as c on true, items where 1=1");
        assert_eq!(
            refs,
            vec![
                TableRef { schema: Some("shop".into()), table: "orders".into(), alias: Some("o".into()) },
                TableRef { schema: None, table: "customers".into(), alias: Some("c".into()) },
                TableRef { schema: None, table: "items".into(), alias: None },
            ]
        );
        assert_eq!(referenced_tables("update t set a = 1")[0].table, "t");
        assert_eq!(referenced_tables("select a from t order by a, b").len(), 1);
        assert_eq!(referenced_tables("insert into logs(a) values (1)")[0].table, "logs");
    }

    #[test]
    fn quoted_names_deletes_and_joins_name_their_tables() {
        assert_eq!(
            referenced_tables("select * from \"Sales\".\"Order Lines\" as ol"),
            vec![TableRef { schema: Some("Sales".into()), table: "Order Lines".into(), alias: Some("ol".into()) }]
        );
        assert_eq!(
            referenced_tables("select * from `shop`.`orders` o"),
            vec![TableRef { schema: Some("shop".into()), table: "orders".into(), alias: Some("o".into()) }]
        );
        assert_eq!(referenced_tables("delete from logs where id = 1")[0], TableRef { schema: None, table: "logs".into(), alias: None });
        // A join keyword after a table is not its alias.
        let refs = referenced_tables("select * from orders left join items i on i.order_id = orders.id natural join notes");
        assert_eq!(
            refs.iter().map(|r| (r.table.as_str(), r.alias.as_deref())).collect::<Vec<_>>(),
            [("orders", None), ("items", Some("i")), ("notes", None)]
        );
        // A subquery names no table of its own; the tables inside it count.
        let refs = referenced_tables("select * from (select * from customers) c");
        assert_eq!(refs.iter().map(|r| r.table.as_str()).collect::<Vec<_>>(), ["customers"]);
        assert!(referenced_tables("select 1").is_empty());
    }

    #[test]
    fn a_qualifier_after_a_quoted_name_and_completions_inside_words() {
        // Inside a word: the prefix is what is before the cursor.
        assert_eq!(site("select custo_id", 10), Site { start: 7, qualifier: None, prefix: "cus".into() });
        assert_eq!(site("from `shop`.or", 14), Site { start: 12, qualifier: Some("shop".into()), prefix: "or".into() });
        // Non-ASCII names are words.
        assert_eq!(site("select prénom", 12), Site { start: 7, qualifier: None, prefix: "prén".into() });
        // An offset past the end is the end.
        assert_eq!(site("select a", 99).prefix, "a");
    }

    #[test]
    fn inserted_names_are_quoted_only_when_the_engine_needs_it() {
        assert_eq!(insert_ident("orders", None), "orders");
        assert_eq!(insert_ident("ORDERS", Some(Engine::Oracle)), "ORDERS");
        assert_eq!(insert_ident("orders", Some(Engine::Oracle)), "\"orders\"");
        assert_eq!(insert_ident("Order Lines", Some(Engine::Postgres)), "\"Order Lines\"");
        assert_eq!(insert_ident("orders", Some(Engine::MySql)), "orders");
        assert_eq!(insert_ident("order lines", Some(Engine::MySql)), "`order lines`");
    }

    fn table(name: &str, schema: &str) -> Candidate {
        Candidate {
            label: name.into(),
            insert: name.into(),
            kind: CompletionItemKind::STRUCT,
            detail: Some(format!("table in {schema}")),
            rank: RANK_TABLE,
            schema: Some(schema.into()),
            uses: 0,
        }
    }

    fn often(schema: Option<&str>, table: &str, uses: u64) -> OftenUsed {
        OftenUsed { schema: schema.map(Into::into), table: table.into(), uses }
    }

    #[test]
    fn often_used_tables_rank_first_most_used_first() {
        // Board ConnImported: `from or` lists orders, order_items (often used), then order_status_log.
        let mut list = vec![table("order_status_log", "public"), table("order_items", "public"), table("orders", "public")];
        let used = [often(Some("public"), "orders", 46), often(None, "order_items", 12), often(Some("audit"), "order_status_log", 9)];
        mark_often_used(&mut list, &used, None, true, None);
        sort_candidates(&mut list);
        let shown: Vec<_> = list.iter().map(|c| (c.label.as_str(), c.detail.as_deref().unwrap_or(""))).collect();
        assert_eq!(
            shown,
            [("orders", "table · often used"), ("order_items", "table · often used"), ("order_status_log", "table in public")]
        );
    }

    #[test]
    fn without_a_snapshot_the_often_used_tables_are_offered_themselves() {
        let mut list = Vec::new();
        mark_often_used(&mut list, &[often(Some("shop"), "orders", 3), often(Some("audit"), "events", 1)], Some("shop"), false, None);
        assert_eq!(list.iter().map(|c| c.label.as_str()).collect::<Vec<_>>(), ["orders"]);
        assert_eq!(list[0].detail.as_deref(), Some("table · often used"));
        // With a snapshot, a table it lacks (dropped) is not offered.
        let mut list = vec![table("customers", "shop")];
        mark_often_used(&mut list, &[often(Some("shop"), "orders", 3)], None, true, None);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].rank, RANK_TABLE);
    }

    #[test]
    fn prefixes() {
        assert!(matches_prefix("customers", "CUS"));
        assert!(matches_prefix("x", ""));
        assert!(!matches_prefix("id", "idx"));
        assert!(!matches_prefix("ä", "a"));
    }

    // --- Words that fit where the caret is (phase 13, E2) -------------------

    fn shop() -> (Vec<DbObject>, HashMap<(String, String), Rc<Vec<ColumnInfo>>>) {
        let col = |n: &str| ColumnInfo {
            name: n.into(),
            data_type: "int".into(),
            nullable: true,
            primary_key: n == "id",
            foreign_key: false,
            default: None,
            bind_type: None,
            generated: false,
            comment: None,
        };
        let tables: &[(&str, &[&str])] = &[
            ("customers", &["id", "email", "country"]),
            ("orders", &["id", "customer_id", "status", "total"]),
            ("order_items", &["order_id", "qty"]),
        ];
        let mut objects = Vec::new();
        let mut columns = HashMap::new();
        for (t, cols) in tables {
            objects.push(DbObject { schema: "public".into(), name: t.to_string(), kind: jnana_db::ObjectKind::Table, row_estimate: None, size_bytes: None });
            columns.insert(("public".into(), t.to_string()), Rc::new(cols.iter().map(|c| col(c)).collect()));
        }
        (objects, columns)
    }

    fn top(text: &str, often: &[OftenUsed]) -> Vec<String> {
        let (objects, columns) = shop();
        let uses = HashMap::new();
        let src = WordSource { engine: Some(Engine::Postgres), objects: Some(&objects), columns: &columns, often, column_uses: &uses };
        word_items(text, text.len(), &src).into_iter().take(3).map(|w| w.insert).collect()
    }

    #[test]
    fn history_ranks_columns_after_set_where_a_qualifier_and_the_first_select_column() {
        let (objects, columns) = shop();
        let uses: HashMap<String, Vec<(String, u32)>> =
            [("orders".to_string(), vec![("STATUS".to_string(), 9), ("total".to_string(), 2)])].into();
        let src = WordSource { engine: Some(Engine::Postgres), objects: Some(&objects), columns: &columns, often: &[], column_uses: &uses };
        let first = |t: &str| word_items(t, t.len(), &src).into_iter().next().map(|w| w.insert);
        // The catalog's spelling, History's order.
        assert_eq!(first("update orders set ").as_deref(), Some("status"));
        assert_eq!(first("select * from orders where ").as_deref(), Some("status"));
        assert_eq!(first("select * from orders where status = 1 and ").as_deref(), Some("total"), "a used column stays below");
        assert_eq!(first("select * from orders o where o.").as_deref(), Some("status"));
        // In GROUP BY the statement's own columns rule, not History.
        assert_eq!(first("select total from orders group by ").as_deref(), Some("total"));
    }

    #[test]
    fn the_alias_the_select_list_uses_and_the_key_that_joins() {
        let pg = Some(Engine::Postgres);
        assert_eq!(pending_alias("select o.id from orders ", 24, pg).as_deref(), Some("o"));
        assert_eq!(pending_alias("select oi.qty from orders ", 26, pg), None, "not this table's initials");
        assert_eq!(pending_alias("select o.id from orders o join order_items ", 43, pg), None, "`oi` is not used");
        assert_eq!(top("select o.id from orders ", &[])[0], "o");
        assert_eq!(top("select * from orders o join customers c on c.", &[])[0], "id", "the primary key");
        assert_eq!(top("select * from orders o join customers c on c.id = o.", &[])[0], "customer_id", "the key naming the other table");
    }

    #[test]
    fn keywords_matching_a_table_being_typed_still_show_after_the_tables() {
        let (objects, columns) = shop();
        let uses = HashMap::new();
        let src = WordSource { engine: Some(Engine::Postgres), objects: Some(&objects), columns: &columns, often: &[], column_uses: &uses };
        let words: Vec<String> = word_items("select * from ord", 17, &src).into_iter().map(|w| w.insert).collect();
        let order = words.iter().position(|w| w == "ORDER").expect("ORDER listed");
        assert!(words.iter().position(|w| w == "orders").is_some_and(|t| t < order), "tables first: {words:?}");
        assert!(!word_items("select * from ", 14, &src).iter().any(|w| w.insert == "ORDER"), "not with nothing typed");
    }

    #[test]
    fn schemas_only_while_typed_and_only_among_several() {
        let (mut objects, columns) = shop();
        let uses = HashMap::new();
        let kinds = |objects: &[DbObject], text: &str| -> Vec<String> {
            let src = WordSource { engine: Some(Engine::Postgres), objects: Some(objects), columns: &columns, often: &[], column_uses: &uses };
            word_items(text, text.len(), &src).into_iter().filter(|w| w.detail.as_deref() == Some("schema")).map(|w| w.label).collect()
        };
        assert!(kinds(&objects, "select * from ").is_empty(), "one schema: none offered");
        objects.push(DbObject { schema: "audit".into(), name: "events".into(), kind: jnana_db::ObjectKind::Table, row_estimate: None, size_bytes: None });
        assert!(kinds(&objects, "select * from ").is_empty(), "nothing typed: tables only");
        assert_eq!(kinds(&objects, "select * from au"), ["audit"]);
    }

    #[test]
    fn words_fit_where_the_caret_is() {
        assert_eq!(top("s", &[])[0], "SELECT", "a statement starts with its keyword");
        assert_eq!(top("select * from orders w", &[])[0], "WHERE");
        assert_eq!(top("select * from o", &[])[0], "order_items", "tables after FROM, no keywords");
        assert!(top("select * from orders where st", &[]).first().is_some_and(|w| w == "status"), "a column of the table named");
        assert!(top("select * from orders o", &[]).is_empty(), "an alias being named");
        assert_eq!(top("select * from orders where status = 'paid' a", &[])[0], "AND");
        assert_eq!(top("select status, count(*) from orders group by status o", &[])[0], "ORDER");
    }

    #[test]
    fn columns_before_their_table_and_aliases_defined_later() {
        let often = [often(Some("public"), "orders", 5)];
        // A select list before FROM: the most used tables' columns.
        assert_eq!(top("select st", &often)[0], "status");
        // `c.` before `from customers c`: the table with those initials.
        assert_eq!(top("select c.", &[]), ["id", "email", "country"]);
        assert_eq!(top("delete ", &[]), ["FROM"]);
        // A whole alias typed: a dot comes next, no word.
        assert!(top("select * from orders o where o", &[]).is_empty());
    }

    #[test]
    fn whole_names_and_used_columns() {
        let (objects, columns) = shop();
        let done = |t: &str| completes_name(t, t.len(), Some(Engine::Postgres), Some(&objects), &columns);
        assert!(done("select * from orders"));
        assert!(!done("select * from order"), "orders and order_items go on");
        assert!(!done("select * from orders where sta"));
        assert_eq!(top("update customers set country = 'GB' w", &[])[0], "WHERE");
        assert_eq!(top("select status, count(*) from orders group by ", &[])[0], "status", "the selected column");
        assert_eq!(top("select id, status from orders where ", &[])[0], "customer_id", "a selected column less likely");
        assert_eq!(top("insert into customers (", &[])[0], "email", "not the key");
    }

    #[test]
    fn review_edge_cases_do_not_panic_or_mislead() {
        let (objects, columns) = shop();
        let uses = HashMap::new();
        // A comment-only buffer with no engine: no panic.
        let none = WordSource { engine: None, objects: Some(&objects), columns: &columns, often: &[], column_uses: &uses };
        let _ = word_items("-- note", 7, &none);
        // A dot inside a string after a multibyte character: no panic, no alias.
        let sql = "select '→o.id' from orders ";
        assert_eq!(pending_alias(sql, sql.len(), Some(Engine::Postgres)), None);
        assert_eq!(pending_alias("select o.id from orders ", 24, Some(Engine::Postgres)).as_deref(), Some("o"));
        // A quote in a comment is not a string.
        assert_eq!(top("select * from orders /* customer's note */ where st", &[])[0], "status");
        assert!(top("select * from orders where status = 'pa", &[]).is_empty(), "inside a string: nothing");
        // COUNT is a function where a column goes.
        let src = WordSource { engine: Some(Engine::Postgres), objects: Some(&objects), columns: &columns, often: &[], column_uses: &uses };
        assert!(word_items("select cou", 10, &src).iter().any(|w| w.insert.eq_ignore_ascii_case("count")));
        // No snapshot: History's tables do not outrank UPDATE at the start.
        let often = [often(None, "updates", 9)];
        let blind = WordSource { engine: Some(Engine::Postgres), objects: None, columns: &columns, often: &often, column_uses: &uses };
        assert_eq!(word_items("up", 2, &blind)[0].insert, "UPDATE");
        assert_eq!(word_items("select * from up", 16, &blind)[0].insert, "updates", "after FROM History stands in");
    }

    #[test]
    fn a_join_condition_only_from_tables_in_scope_and_quoted_as_written() {
        let sql = "select * from orders o join customers c on ";
        let later = format!("{sql}true join order_items oi on oi.order_id = o.id");
        let (objects, columns) = shop();
        let uses = HashMap::new();
        let src = WordSource { engine: Some(Engine::Postgres), objects: Some(&objects), columns: &columns, often: &[], column_uses: &uses };
        let conds: Vec<String> = word_items(&later, sql.len(), &src).into_iter().filter(|w| w.detail.as_deref() == Some("join condition")).map(|w| w.insert).collect();
        assert_eq!(conds, ["c.id = o.customer_id"], "oi is not in scope yet");
        let quoted = "select * from orders as \"Order rows\" join customers c on ";
        assert_eq!(top(quoted, &[])[0], "c.id = \"Order rows\".customer_id");
    }

    #[test]
    fn a_join_condition_from_the_column_names() {
        assert_eq!(top("select * from orders o join customers c on ", &[])[0], "c.id = o.customer_id");
        assert_eq!(top("select * from customers c join orders o on ", &[])[0], "o.customer_id = c.id");
    }
}
