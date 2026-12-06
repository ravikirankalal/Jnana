//! How good the editor's suggestions are (phase 13, E1): a headless eval.
//!
//! Realistic statements are typed keystroke by keystroke through the same
//! pipeline the editor uses ([`crate::suggest::plan`], Words from
//! [`crate::complete::word_items`], History's continuations and recent
//! queries from a real [`History`] in a temporary folder, then
//! [`Suggest::build`]), against fixture catalogs of the shop schema in
//! PostgreSQL, MariaDB and Oracle and a fixture History per engine.
//!
//! At every keystroke the eval compares what the user types next with the
//! grey text and the list:
//!
//! - **grey top-1:** at positions where the next token is a word (keyword
//!   or name, mid-word or after a space; not inside a string literal), the
//!   share where the grey text's first word is exactly the rest of that
//!   word (case aside).
//! - **list top-3:** at the same positions, the share where one of the
//!   list's first three rows gives that word (or is the whole statement).
//! - **saved:** keystrokes saved by a user who takes the grey text with
//!   → (all of it) or Tab (its first word) whenever it is right, and types
//!   otherwise; over the statement's length.
//! - **wrong grey:** of every keystroke that shows grey text, the share
//!   whose grey text the user then types over (any token kind, typos too).
//! - **p95:** one suggest call (plan, Words, History, model), p95 of all.
//!
//! The scorecard goes to stdout and to `target/suggest-eval.txt` (every
//! miss to `target/suggest-eval-misses.txt`). Floors (just under the
//! measured numbers) keep a regression from passing.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::rc::Rc;
use std::time::{Duration, Instant};

use chrono::Local;
use jnana_db::history::{History, HistoryLimits, NewRun, OftenUsed};
use jnana_db::{ColumnInfo, DbObject, Engine, ObjectKind};

use crate::complete::{WordSource, completes_name, word_items};
use crate::suggest::{Cont, Found, Recent, Row, Suggest, Switches, Word, kind_word, plan_with};

// ---------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------

/// The shop schema: (table, kind, columns as (name, PostgreSQL type,
/// MariaDB type, Oracle type)).
type Col = (&'static str, &'static str, &'static str, &'static str);
const SHOP: &[(&str, ObjectKind, &[Col])] = &[
    (
        "customers",
        ObjectKind::Table,
        &[
            ("id", "int8", "bigint", "NUMBER"),
            ("email", "text", "varchar(255)", "VARCHAR2"),
            ("full_name", "text", "varchar(255)", "VARCHAR2"),
            ("country", "bpchar", "char(2)", "CHAR"),
            ("is_active", "bool", "tinyint(1)", "NUMBER"),
            ("metadata", "jsonb", "json", "CLOB"),
            ("created_at", "timestamptz", "datetime", "TIMESTAMP"),
        ],
    ),
    (
        "products",
        ObjectKind::Table,
        &[
            ("id", "int4", "int", "NUMBER"),
            ("sku", "text", "varchar(64)", "VARCHAR2"),
            ("name", "text", "varchar(255)", "VARCHAR2"),
            ("price", "numeric", "decimal(10,2)", "NUMBER"),
            ("stock", "int4", "int", "NUMBER"),
        ],
    ),
    (
        "orders",
        ObjectKind::Table,
        &[
            ("id", "int8", "bigint", "NUMBER"),
            ("customer_id", "int8", "bigint", "NUMBER"),
            ("status", "text", "varchar(32)", "VARCHAR2"),
            ("total", "numeric", "decimal(12,2)", "NUMBER"),
            ("placed_at", "timestamptz", "datetime", "TIMESTAMP"),
            ("ref", "uuid", "char(36)", "VARCHAR2"),
        ],
    ),
    (
        "order_items",
        ObjectKind::Table,
        &[("order_id", "int8", "bigint", "NUMBER"), ("product_id", "int4", "int", "NUMBER"), ("qty", "int4", "int", "NUMBER")],
    ),
    (
        "revenue_by_country",
        ObjectKind::View,
        &[("country", "bpchar", "char(2)", "CHAR"), ("orders", "int8", "bigint", "NUMBER"), ("revenue", "numeric", "decimal(34,2)", "NUMBER")],
    ),
];

/// One engine's catalog as the editor knows it: the objects, every
/// table's columns (as once fetched), and History's often used tables.
struct Catalog {
    engine: Engine,
    objects: Vec<DbObject>,
    columns: HashMap<(String, String), Rc<Vec<ColumnInfo>>>,
}

fn catalog(engine: Engine) -> Catalog {
    let (schema, upper) = match engine {
        Engine::Postgres => ("public", false),
        Engine::MySql => ("shop", false),
        Engine::Oracle => ("JNANA", true),
    };
    let case = |s: &str| if upper { s.to_uppercase() } else { s.to_string() };
    let mut objects = Vec::new();
    let mut columns = HashMap::new();
    for (table, kind, cols) in SHOP {
        objects.push(DbObject { schema: schema.into(), name: case(table), kind: *kind, row_estimate: None, size_bytes: None });
        let cols: Vec<ColumnInfo> = cols
            .iter()
            .map(|(name, pg, my, ora)| ColumnInfo {
                name: case(name),
                data_type: match engine {
                    Engine::Postgres => pg,
                    Engine::MySql => my,
                    Engine::Oracle => ora,
                }
                .to_string(),
                nullable: true,
                primary_key: *name == "id",
                foreign_key: name.ends_with("_id"),
                default: None,
                bind_type: None,
            })
            .collect();
        columns.insert((schema.to_lowercase(), table.to_lowercase()), Rc::new(cols));
    }
    Catalog { engine, objects, columns }
}

/// About 30 past runs on one connection (repeats run more than once), in
/// the engine's own dialect.
fn history_runs(engine: Engine) -> Vec<(&'static str, u32)> {
    let common: Vec<(&str, u32)> = vec![
        ("select * from customers where country = 'IN'", 3),
        ("select id, email, full_name from customers where is_active = 1", 1),
        ("select * from orders where status = 'paid' order by placed_at desc", 2),
        ("select id, total from orders where customer_id = 42", 1),
        ("select o.id, o.total, c.full_name from orders o join customers c on c.id = o.customer_id where o.status = 'paid'", 2),
        ("select c.country, count(*) from customers c group by c.country order by count(*) desc", 1),
        ("select status, count(*), sum(total) from orders group by status", 2),
        ("update orders set status = 'shipped' where id = 1001", 1),
        ("insert into products (sku, name, price, stock) values ('SKU-1', 'Widget', 9.99, 10)", 1),
        ("delete from order_items where order_id = 1001", 1),
        ("select p.name, oi.qty from order_items oi join products p on p.id = oi.product_id where oi.order_id = 1001", 1),
        ("select * from products where price > 100 order by price desc", 2),
        ("select * from revenue_by_country order by revenue desc", 1),
        ("select email from customers where country = 'DE' and is_active = 1", 1),
        ("select count(*) from orders where status = 'refunded'", 1),
        ("update customers set is_active = 0 where email = 'x@y.z'", 1),
        ("update products set stock = stock - 1 where sku = 'SKU-2'", 1),
    ];
    let dialect: Vec<(&str, u32)> = match engine {
        Engine::Postgres => vec![
            ("select count(*) from orders where placed_at >= now() - interval '7 days'", 2),
            ("select * from customers order by created_at desc limit 20", 2),
        ],
        Engine::MySql => vec![
            ("select count(*) from orders where placed_at >= now() - interval 7 day", 2),
            ("select * from customers order by created_at desc limit 20", 2),
        ],
        Engine::Oracle => vec![
            ("select count(*) from orders where placed_at >= systimestamp - 7", 2),
            ("select * from customers order by created_at desc fetch first 20 rows only", 2),
        ],
    };
    common.into_iter().chain(dialect).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Kind {
    SelectList,
    FromJoin,
    Where,
    GroupOrder,
    Dml,
    OracleUpper,
    Typo,
    ColdStart,
    Repeat,
}

impl Kind {
    fn label(self) -> &'static str {
        match self {
            Kind::SelectList => "select list",
            Kind::FromJoin => "from/join",
            Kind::Where => "where/and",
            Kind::GroupOrder => "group/order",
            Kind::Dml => "insert/update/delete",
            Kind::OracleUpper => "oracle upper case",
            Kind::Typo => "typo",
            Kind::ColdStart => "cold start",
            Kind::Repeat => "repeat from history",
        }
    }
}

/// One statement typed. In `keys`, `~` is a backspace (a typo fixed).
struct Scenario {
    engine: Engine,
    kind: Kind,
    keys: &'static str,
}

const fn sc(engine: Engine, kind: Kind, keys: &'static str) -> Scenario {
    Scenario { engine, kind, keys }
}

/// At least 40 statements across the engines.
fn corpus() -> Vec<Scenario> {
    use Engine::{MySql as My, Oracle as Ora, Postgres as Pg};
    use Kind::*;
    let mut out = Vec::new();
    for e in [Pg, My, Ora] {
        out.extend([
            sc(e, SelectList, "select id, email, full_name, country from customers"),
            sc(e, SelectList, "select sku, name, price from products where stock > 0"),
            sc(e, FromJoin, "select o.id, c.email from orders o join customers c on c.id = o.customer_id"),
            sc(e, FromJoin, "select oi.qty, p.sku from order_items oi join products p on p.id = oi.product_id"),
            sc(e, Where, "select * from orders where status = 'paid' and total > 100"),
            sc(e, Where, "select id, full_name from customers where country = 'IN' and is_active = 1"),
            sc(e, GroupOrder, "select country, count(*) from customers group by country order by country"),
            sc(e, GroupOrder, "select status, sum(total) from orders group by status order by status"),
            sc(e, Dml, "update customers set is_active = 0 where id = 7"),
            sc(e, Dml, "delete from orders where status = 'cancelled'"),
            sc(e, Dml, "insert into customers (email, full_name, country) values ('a@b.c', 'Ada', 'GB')"),
            sc(e, Typo, "select * from cusr~tomers where country = 'DE'"),
            sc(e, Repeat, "select * from orders where status = 'paid' order by placed_at desc"),
            sc(e, ColdStart, "select id, status from orders where customer_id = 42"),
        ]);
    }
    out.extend([
        sc(Ora, OracleUpper, "SELECT ID, FULL_NAME FROM CUSTOMERS WHERE COUNTRY = 'IN'"),
        sc(Ora, OracleUpper, "SELECT O.ID, O.TOTAL FROM ORDERS O WHERE O.STATUS = 'paid'"),
        sc(Ora, OracleUpper, "UPDATE PRODUCTS SET STOCK = 0 WHERE SKU = 'SKU-1'"),
        sc(Pg, ColdStart, "select * from products order by price desc limit 5"),
        sc(My, ColdStart, "select c.email, o.total from customers c join orders o on o.customer_id = c.id"),
    ]);
    out
}

// ---------------------------------------------------------------------------
// The pipeline under test
// ---------------------------------------------------------------------------

struct Ctx<'a> {
    cat: &'a Catalog,
    history: &'a History,
    connection: uuid::Uuid,
    often: Vec<OftenUsed>,
    /// History's often used columns by lower-cased table (read once, as
    /// the editor caches them per History change).
    column_uses: HashMap<String, Vec<(String, u32)>>,
}

/// What the editor would suggest with `text` typed and the caret at its end.
fn suggest_at(ctx: &Ctx, text: &str) -> Suggest {
    let caret = text.len();
    let engine = ctx.cat.engine;
    let names = |t: &str, c: usize| completes_name(t, c, Some(engine), Some(&ctx.cat.objects), &ctx.cat.columns);
    let Some(p) = plan_with(text, caret, Some(engine), false, &names) else { return Suggest::none() };
    let words = if p.want_words {
        let src = WordSource { engine: Some(engine), objects: Some(&ctx.cat.objects), columns: &ctx.cat.columns, often: &ctx.often, column_uses: &ctx.column_uses };
        word_items(&p.words_text, p.words_offset, &src)
            .into_iter()
            .map(|w| Word {
                insert: if p.space { format!(" {}", w.insert) } else { w.insert },
                kind: kind_word(Some(w.kind), w.detail.as_deref()),
                start: p.start,
            })
            .collect()
    } else {
        Vec::new()
    };
    let (continuations, recent) = if p.typed.trim().is_empty() {
        (Vec::new(), Vec::new())
    } else {
        let conts = ctx.history.continuations(ctx.connection, &p.typed, engine, 8).expect("continuations");
        let recent = ctx.history.recent_matching(ctx.connection, &p.typed, 8).expect("recent");
        (
            conts.into_iter().map(|c| Cont { insert: c.insert, first_word: c.first_word, strong: c.strong, dominant: c.share >= jnana_db::suggest::DOMINANT_SHARE, time: None }).collect(),
            recent.into_iter().map(|q| Recent { sql: q.sql, name: q.name, hits: q.hits, time: None }).collect(),
        )
    };
    let found = Found { words, continuations, recent, statement: p.statement, sure: p.sure };
    Suggest::build(text, caret, &p.prefix, found, Switches::default())
}

// ---------------------------------------------------------------------------
// Scoring
// ---------------------------------------------------------------------------

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$' || c == '#'
}

/// The next token of `f` from `i` (white space first skipped): its end, and
/// whether it is a word (keyword or name).
fn next_token(f: &str, i: usize) -> Option<(usize, bool)> {
    let j = i + (f[i..].len() - f[i..].trim_start().len());
    let rest = &f[j..];
    let c = rest.chars().next()?;
    let len = if is_word_char(c) {
        rest.find(|c: char| !is_word_char(c)).unwrap_or(rest.len())
    } else if c == '\'' {
        rest[1..].find('\'').map_or(rest.len(), |k| k + 2)
    } else if "<>=!|".contains(c) {
        rest.find(|c: char| !"<>=!|".contains(c)).unwrap_or(rest.len())
    } else {
        c.len_utf8()
    };
    // A word only when the whole word starts with a letter (not a number).
    let word_start = f[..j].char_indices().rev().take_while(|(_, c)| is_word_char(*c)).last().map_or(j, |(k, _)| k);
    let word = is_word_char(c) && f[word_start..].chars().next().is_some_and(|c| c.is_alphabetic() || c == '_');
    Some((j + len, word))
}

/// Equal as SQL: case folded outside quotes, exact inside them (`'IN'` is
/// not `'in'`).
fn eq_ci(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut quote: Option<char> = None;
    for (x, y) in a.chars().zip(b.chars()) {
        let same = if quote.is_some() { x == y } else { x.eq_ignore_ascii_case(&y) };
        if !same {
            return false;
        }
        match quote {
            Some(q) if x == q => quote = None,
            None if matches!(x, '\'' | '"' | '`') => quote = Some(x),
            _ => {}
        }
    }
    true
}

/// `take` inserted at `i` is what the user goes on to type, ending on a
/// token boundary.
fn fits(f: &str, i: usize, take: &str) -> bool {
    let end = i + take.len();
    !take.is_empty()
        && end <= f.len()
        && f.is_char_boundary(end)
        && eq_ci(&f[i..end], take)
        && (end == f.len() || !(f[end..].starts_with(is_word_char) && take.ends_with(is_word_char)))
}

/// Whether the grey text's first word is the next token.
fn grey_right(s: &Suggest, f: &str, i: usize) -> Option<bool> {
    let g = s.grey()?;
    let (end, _) = next_token(f, i)?;
    // Exactly the next token: a longer insert (a join condition) is not
    // top-1 for its first token; saved keys still credit it.
    Some(fits(f, i, g.first()) && i + g.first().len() == end)
}

fn collapse(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// Whether one of the list's first three rows gives the next token.
fn top3_right(s: &Suggest, f: &str, i: usize) -> bool {
    let Some((end, _)) = next_token(f, i) else { return false };
    s.rows().iter().take(3).any(|r| match r {
        Row::Word { insert, start, .. } => fits(f, *start, insert) && start + insert.len() >= end,
        Row::Cont { insert, first_word, .. } => {
            let fw = &insert[first_word.clone()];
            fits(f, i, fw) && i + fw.len() >= end
        }
        Row::Query { sql, .. } => collapse(sql) == collapse(f),
    })
}

/// The text after each keystroke (`~` is a backspace), and the final text.
fn keystrokes(keys: &str) -> (Vec<String>, String) {
    let mut text = String::new();
    let mut states = Vec::new();
    for c in keys.chars() {
        if c == '~' {
            text.pop();
        } else {
            text.push(c);
        }
        states.push(text.clone());
    }
    (states, text)
}

#[derive(Default, Clone)]
struct Tally {
    /// Keystroke positions whose next token is a word.
    word_positions: u32,
    top1: u32,
    top3: u32,
    /// Keystrokes that showed grey text, and those typed over.
    grey_shown: u32,
    grey_wrong: u32,
    /// Keys used by the grey-taking user, and the statement's length.
    keys_used: u32,
    chars: u32,
    latencies: Vec<Duration>,
}

impl Tally {
    fn add(&mut self, o: &Tally) {
        self.word_positions += o.word_positions;
        self.top1 += o.top1;
        self.top3 += o.top3;
        self.grey_shown += o.grey_shown;
        self.grey_wrong += o.grey_wrong;
        self.keys_used += o.keys_used;
        self.chars += o.chars;
        self.latencies.extend(o.latencies.iter().copied());
    }
    fn pct(n: u32, d: u32) -> f64 {
        if d == 0 { 0.0 } else { 100.0 * n as f64 / d as f64 }
    }
    fn top1(&self) -> f64 {
        Self::pct(self.top1, self.word_positions)
    }
    fn top3(&self) -> f64 {
        Self::pct(self.top3, self.word_positions)
    }
    fn wrong(&self) -> f64 {
        Self::pct(self.grey_wrong, self.grey_shown)
    }
    fn saved(&self) -> f64 {
        100.0 - Self::pct(self.keys_used, self.chars)
    }
    fn p95_ms(&self) -> f64 {
        let mut l = self.latencies.clone();
        if l.is_empty() {
            return 0.0;
        }
        l.sort();
        l[((l.len() as f64 * 0.95).ceil() as usize).saturating_sub(1).min(l.len() - 1)].as_secs_f64() * 1000.0
    }
    fn row(&self, label: &str) -> String {
        format!(
            "{label:<22} {:>6.1}% {:>6.1}% {:>6.1}% {:>6.1}% {:>7.2} ms  ({} word positions, {} grey shown)\n",
            self.top1(),
            self.top3(),
            self.saved(),
            self.wrong(),
            self.p95_ms(),
            self.word_positions,
            self.grey_shown
        )
    }
}

/// A position where the suggestion missed, for the worst list.
struct Miss {
    top3_hit: bool,
    typed: String,
    expected: String,
    grey: Option<String>,
    top3: Vec<String>,
}

fn row_text(r: &Row) -> String {
    match r {
        Row::Word { insert, kind, .. } => format!("{insert} ({kind})"),
        Row::Cont { insert, .. } => format!("…{insert}"),
        Row::Query { sql, .. } => format!("query: {sql}"),
    }
}

fn run_scenario(ctx: &Ctx, s: &Scenario) -> (Tally, Vec<Miss>) {
    let mut t = Tally::default();
    let mut misses = Vec::new();
    let (states, f) = keystrokes(s.keys);
    // Typing it all, keystroke by keystroke.
    for text in &states {
        let at = Instant::now();
        let sug = suggest_at(ctx, text);
        t.latencies.push(at.elapsed());
        let on_track = f.starts_with(text.as_str());
        let i = text.len();
        if sug.grey().is_some() {
            t.grey_shown += 1;
            // Wrong: the grey text's first word is not what comes next. A
            // longer insert that fits (a join condition) is not wrong, only
            // not top-1 (`grey_right`).
            if !on_track || !sug.grey().is_some_and(|g| fits(&f, i, g.first())) {
                t.grey_wrong += 1;
            }
        }
        if !on_track {
            continue;
        }
        let Some((end, true)) = next_token(&f, i) else { continue };
        // Inside a string literal: a value, not a word.
        if f[..i].matches('\'').count() % 2 == 1 {
            continue;
        }
        t.word_positions += 1;
        let top1 = grey_right(&sug, &f, i) == Some(true);
        let top3 = top3_right(&sug, &f, i);
        t.top1 += top1 as u32;
        t.top3 += top3 as u32;
        if !top1 || !top3 {
            misses.push(Miss {
                top3_hit: top3,
                typed: text.clone(),
                expected: f[i..end].to_string(),
                grey: sug.grey().map(|g| g.text().to_string()),
                top3: sug.rows().iter().take(3).map(row_text).collect(),
            });
        }
    }
    // A user who takes the grey text whenever it is right.
    let mut text = String::new();
    let mut keys = 0u32;
    while text.len() < f.len() {
        let i = text.len();
        let sug = if i > 0 { suggest_at(ctx, &text) } else { Suggest::none() };
        let take = sug.grey().and_then(|g| {
            if fits(&f, i, g.text()) {
                Some(g.text().len())
            } else if fits(&f, i, g.first()) {
                Some(g.first().len())
            } else {
                None
            }
        });
        let n = take.unwrap_or_else(|| f[i..].chars().next().map_or(1, char::len_utf8));
        text.push_str(&f[i..i + n]);
        keys += 1;
    }
    t.keys_used = keys;
    t.chars = f.chars().count() as u32;
    (t, misses)
}

fn engine_label(e: Engine) -> &'static str {
    match e {
        Engine::Postgres => "PostgreSQL",
        Engine::MySql => "MariaDB",
        Engine::Oracle => "Oracle",
    }
}

/// Runs the corpus; returns the scorecard and the overall tally.
fn evaluate() -> (String, Tally) {
    let dir = std::env::temp_dir().join(format!("jnana-suggest-eval-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).expect("temp folder");
    let history = History::open(&dir, HistoryLimits::default()).expect("history");
    let mut connections = HashMap::new();
    let now = Local::now();
    for engine in [Engine::Postgres, Engine::MySql, Engine::Oracle] {
        let id = uuid::Uuid::new_v4();
        connections.insert(engine, id);
        let mut minutes = 0i64;
        for (sql, runs) in history_runs(engine) {
            for _ in 0..runs {
                minutes += 37;
                history.record_run(NewRun {
                    connection: id,
                    engine: Some(engine),
                    sql: sql.to_string(),
                    at: now - chrono::Duration::minutes(minutes),
                    ok: true,
                    summary: "ok".into(),
                    ..Default::default()
                });
            }
        }
    }
    history.flush();
    let catalogs: HashMap<Engine, Catalog> = [Engine::Postgres, Engine::MySql, Engine::Oracle].into_iter().map(|e| (e, catalog(e))).collect();

    let mut by_engine: HashMap<Engine, Tally> = HashMap::new();
    let mut by_kind: HashMap<Kind, Tally> = HashMap::new();
    let mut all = Tally::default();
    let mut scenarios: Vec<(f64, &Scenario, Tally, Vec<Miss>)> = Vec::new();
    let corpus = corpus();
    for s in &corpus {
        // Cold start: a connection History has never seen.
        let connection = if s.kind == Kind::ColdStart { uuid::Uuid::new_v4() } else { connections[&s.engine] };
        let often = history.often_used_tables(connection, 90, 20).unwrap_or_default();
        let column_uses = catalogs[&s.engine]
            .objects
            .iter()
            .map(|o| (o.name.to_lowercase(), history.often_used_columns(connection, &o.name, 90, 30).unwrap_or_default()))
            .collect();
        let ctx = Ctx { cat: &catalogs[&s.engine], history: &history, connection, often, column_uses };
        let (t, misses) = run_scenario(&ctx, s);
        by_engine.entry(s.engine).or_default().add(&t);
        by_kind.entry(s.kind).or_default().add(&t);
        all.add(&t);
        let score = (t.top1() + t.top3()) / 2.0;
        scenarios.push((score, s, t, misses));
    }
    let _ = std::fs::remove_dir_all(&dir);

    let mut out = String::new();
    let head = format!("{:<22} {:>7} {:>7} {:>7} {:>7} {:>10}\n", "", "top-1", "top-3", "saved", "wrong", "p95");
    let _ = writeln!(out, "Suggestion eval: {} statements, {} keystrokes\n", corpus.len(), all.latencies.len());
    out.push_str(&head);
    out.push_str(&all.row("ALL"));
    out.push_str("\nBy engine\n");
    out.push_str(&head);
    for e in [Engine::Postgres, Engine::MySql, Engine::Oracle] {
        out.push_str(&by_engine[&e].row(engine_label(e)));
    }
    out.push_str("\nBy kind\n");
    out.push_str(&head);
    let mut kinds: Vec<_> = by_kind.iter().collect();
    kinds.sort_by_key(|(k, _)| **k);
    for (k, t) in kinds {
        out.push_str(&t.row(k.label()));
    }
    // Every miss, for digging (not part of the scorecard).
    let mut all_misses = String::new();
    for (_, s, _, misses) in &scenarios {
        for m in misses {
            let _ = writeln!(
                all_misses,
                "{} {} · {} · `{}|` expected `{}` · grey {} · top 3 {:?}",
                if m.top3_hit { "listed" } else { "MISSED" },
                engine_label(s.engine),
                s.kind.label(),
                m.typed,
                m.expected,
                m.grey.as_deref().map_or("none".to_string(), |g| format!("`{g}`")),
                m.top3
            );
        }
    }
    write_report("suggest-eval-misses.txt", &all_misses);
    out.push_str("\nWorst 10 scenarios\n");
    scenarios.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (score, s, t, misses) in scenarios.iter().take(10) {
        let _ = writeln!(
            out,
            "\n[{:.0}] {} · {} · top-1 {:.0}% top-3 {:.0}% saved {:.0}% wrong {:.0}%\n    {}",
            score,
            engine_label(s.engine),
            s.kind.label(),
            t.top1(),
            t.top3(),
            t.saved(),
            t.wrong(),
            s.keys
        );
        for m in misses.iter().take(4) {
            let _ = writeln!(
                out,
                "    at `{}|` expected `{}` · grey {} · top 3 {:?}",
                m.typed,
                m.expected,
                m.grey.as_deref().map_or("none".to_string(), |g| format!("`{g}`")),
                m.top3
            );
        }
    }
    (out, all)
}

/// Writes a report into the workspace's `target/`, made if missing; a
/// failed write fails the eval with its path.
fn write_report(name: &str, text: &str) {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target");
    let path = dir.join(name);
    if let Err(e) = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, text)) {
        panic!("could not write {}: {e}", path.display());
    }
}

#[test]
fn suggestion_eval_scorecard() {
    let (card, all) = evaluate();
    println!("{card}");
    write_report("suggest-eval.txt", &card);
    // Floors, just under the numbers measured after phase 13 stage 3
    // (top-1 76.9%, top-3 93.1%, wrong 6.4%): a regression below them fails.
    assert!(all.top1() >= 76.0, "grey top-1 fell\n{card}");
    assert!(all.top3() >= 92.5, "list top-3 fell\n{card}");
    assert!(all.wrong() <= 7.0, "wrong grey rose\n{card}");
    assert!(all.p95_ms() < 30.0, "a suggest call got slow\n{card}");
}

#[test]
fn the_scorer_reads_tokens_and_fits() {
    let f = "select o.id from orders o where status = 'paid'";
    assert_eq!(next_token(f, 0), Some((6, true)));
    assert_eq!(next_token(f, 3), Some((6, true)));
    assert_eq!(next_token(f, 6), Some((8, true)));
    assert_eq!(next_token(f, 8), Some((9, false)));
    let eq = f.find('=').unwrap();
    assert_eq!(next_token(f, eq - 1), Some((eq + 1, false)));
    assert_eq!(next_token(f, eq + 1), Some((f.len(), false)));
    assert!(fits(f, 3, "ect"));
    assert!(!fits(f, 3, "e"), "a part of a word does not fit");
    assert!(fits(f, 6, " o"));
    assert!(fits("SELECT", 0, "sel") == false);
    assert!(fits("SELECT x", 0, "select"));
    let (states, fin) = keystrokes("ab~c");
    assert_eq!(states, ["a", "ab", "a", "ac"]);
    assert_eq!(fin, "ac");
}
