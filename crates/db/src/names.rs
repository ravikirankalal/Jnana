//! Query names (phase 12): the `-- jnana: <name>` comment on the line
//! directly above a statement, a name made from the SQL on this computer,
//! and whether a run adds, updates or keeps it.
//!
//! The rules (board Rules):
//! - No comment above: a run adds one.
//! - A Jnana name, and the query changed since Jnana wrote it: a run
//!   writes a new one. Unchanged: left alone.
//! - A Jnana name that differs from the last one Jnana wrote there: the
//!   user's, kept.
//! - Any other comment directly above (`--`, `/* */`, sqlc's `-- name:`,
//!   MySQL's `#`, Oracle's `REM`): never touched, no name.
//! - A comment followed by a blank line does not belong to the statement.
//! - Commands (`\d`, SET, SHOW, BEGIN, COMMIT, ROLLBACK, USE, ALTER
//!   SESSION, …) are never named.

use std::ops::Range;

use crate::Engine;
use crate::sql::{self, TokenKind};

/// The start of a Jnana name comment.
pub const PREFIX: &str = "-- jnana:";

/// Names are cut to this many characters (at a word).
const MAX_CHARS: usize = 48;

/// What sits on the line directly above a statement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Above {
    Nothing,
    /// `-- jnana: X` → X.
    Jnana(String),
    /// Any other comment: never touched.
    OtherComment,
}

/// What a run does to a statement's name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Add(String),
    Update { old: String, new: String },
    Keep,
}

// ---------------------------------------------------------------------------
// Finding the comment
// ---------------------------------------------------------------------------

/// The start of the line holding byte `at`.
fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |i| i + 1)
}

/// The end of the line holding byte `at` (before its `\n`, and before a `\r`).
fn line_end(text: &str, at: usize) -> usize {
    let end = text[at..].find('\n').map_or(text.len(), |i| at + i);
    if end > at && text.as_bytes()[end - 1] == b'\r' { end - 1 } else { end }
}

/// The name in a `-- jnana: X` line (any case and spacing after `--`).
fn jnana_name(line: &str) -> Option<String> {
    let rest = line.trim().strip_prefix("--")?.trim_start();
    if rest.len() < 6 || !rest[..6].eq_ignore_ascii_case("jnana:") {
        return None;
    }
    let name = rest[6..].trim();
    // Jnana's own markers (`-- jnana: table-tab connection=…` in table tabs)
    // are not names: they read as any other comment.
    let marker = name.split_whitespace().next().unwrap_or_default();
    if marker == "table-tab" {
        return None;
    }
    Some(name.to_string())
}

/// Whether a trimmed line starts a comment in `engine`'s SQL (or SQL*Plus).
fn is_comment_line(line: &str, engine: Engine) -> bool {
    let l = line.trim_start();
    if l.starts_with("--") || l.starts_with("/*") {
        return true;
    }
    match engine {
        Engine::MySql => l.starts_with('#'),
        Engine::Oracle => {
            let word: String = l.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
            let rest = &l[word.len()..];
            (word.eq_ignore_ascii_case("REM") || word.eq_ignore_ascii_case("REMARK")) && (rest.is_empty() || rest.starts_with(char::is_whitespace))
        }
        Engine::Postgres => false,
    }
}

/// Where the statement's own SQL starts: past whitespace and the comment
/// lines a statement splitter may have kept at its front.
fn code_start(text: &str, stmt_start: usize, engine: Engine) -> usize {
    let mut i = stmt_start.min(text.len());
    loop {
        let rest = &text[i..];
        let trimmed = rest.trim_start();
        i += rest.len() - trimmed.len();
        if trimmed.starts_with("/*") {
            match trimmed[2..].find("*/") {
                Some(p) => i += 2 + p + 2,
                None => return text.len(),
            }
            continue;
        }
        // A line comment counts only where it starts its line's code.
        let ls = line_start(text, i);
        if text[ls..i].trim().is_empty() && is_comment_line(trimmed, engine) {
            i = text[i..].find('\n').map_or(text.len(), |p| i + p + 1);
            continue;
        }
        return i;
    }
}

/// The comment directly above the statement starting at byte `stmt_start`
/// in `text`, and the range of that comment (a block comment's whole
/// span; otherwise its line, without the line break).
pub fn above(text: &str, stmt_start: usize, engine: Engine) -> (Above, Option<Range<usize>>) {
    let code = code_start(text, stmt_start, engine);
    let ls = line_start(text, code);
    // Code before the statement on its own line: nothing is above it.
    if !text[ls..code].trim().is_empty() || ls == 0 {
        return (Above::Nothing, None);
    }
    let prev_start = line_start(text, ls - 1);
    let prev_end = line_end(text, prev_start);
    let prev = &text[prev_start..prev_end];
    let t = prev.trim();
    if t.is_empty() {
        return (Above::Nothing, None);
    }
    if let Some(name) = jnana_name(t) {
        return (Above::Jnana(name), Some(prev_start..prev_end));
    }
    // The end of a block comment: its whole span.
    if t.ends_with("*/") {
        let close = prev_start + prev.rfind("*/").unwrap_or(0);
        if let Some(open) = text[..close].rfind("/*") {
            let open_line = line_start(text, open);
            // Only a comment that starts its line; `x /* y */` is code.
            if text[open_line..open].trim().is_empty() {
                return (Above::OtherComment, Some(open..prev_end));
            }
        }
        return (Above::Nothing, None);
    }
    if is_comment_line(t, engine) {
        return (Above::OtherComment, Some(prev_start..prev_end));
    }
    (Above::Nothing, None)
}

// ---------------------------------------------------------------------------
// Deciding and editing
// ---------------------------------------------------------------------------

/// What a run does: `last_written` is the name Jnana last wrote at this
/// statement (None if never), `named_sql` the statement's normalised SQL
/// when it was named. Whitespace, comments and keyword case are not a
/// change (History's normalisation).
pub fn decide(above: &Above, sql: &str, last_written: Option<&str>, named_sql: Option<&str>, engine: Engine) -> Decision {
    match above {
        Above::OtherComment => Decision::Keep,
        Above::Nothing => generate(sql, engine).map_or(Decision::Keep, Decision::Add),
        Above::Jnana(current) => {
            // A name Jnana didn't write (or doesn't remember writing) is the user's.
            let Some(last) = last_written else { return Decision::Keep };
            if current.trim() != last.trim() {
                return Decision::Keep;
            }
            let Some(named) = named_sql else { return Decision::Keep };
            let now = crate::history::normalize(sql, engine);
            if now == named || now == crate::history::normalize(named, engine) {
                return Decision::Keep;
            }
            match generate(sql, engine) {
                Some(new) if new != current.trim() => Decision::Update { old: current.trim().to_string(), new },
                _ => Decision::Keep,
            }
        }
    }
}

/// One line, whatever was typed.
fn one_line(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The text edit for a decision: insert `-- jnana: X` on its own line
/// above the statement (with the statement's indentation), or replace the
/// name line. None for Keep, an empty name, or an update with no Jnana
/// line above.
pub fn edit(text: &str, stmt_start: usize, decision: &Decision, engine: Engine) -> Option<(Range<usize>, String)> {
    let name = match decision {
        Decision::Keep => return None,
        Decision::Add(n) => one_line(n),
        Decision::Update { new, .. } => one_line(new),
    };
    if name.is_empty() {
        return None;
    }
    let (found, range) = above(text, stmt_start, engine);
    match (found, range) {
        // A name already there is replaced, whatever the decision said.
        (Above::Jnana(_), Some(r)) => {
            let line = &text[r.clone()];
            let indent = &line[..line.len() - line.trim_start().len()];
            Some((r, format!("{indent}{PREFIX} {name}")))
        }
        (_, _) if matches!(decision, Decision::Update { .. }) => None,
        _ => {
            let code = code_start(text, stmt_start, engine);
            let ls = line_start(text, code);
            if text[ls..code].trim().is_empty() {
                let indent = &text[ls..code];
                let nl = if text[..ls].ends_with("\r\n") { "\r\n" } else { "\n" };
                Some((ls..ls, format!("{indent}{PREFIX} {name}{nl}")))
            } else {
                // The statement shares a line with code before it: it moves
                // to a line of its own, under its name.
                Some((code..code, format!("\n{PREFIX} {name}\n")))
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Making a name
// ---------------------------------------------------------------------------

/// A token of the statement: its kind, text and upper-cased text.
#[derive(Clone, Copy)]
struct Tok<'a> {
    kind: TokenKind,
    text: &'a str,
}

impl Tok<'_> {
    fn up(&self) -> String {
        self.text.to_ascii_uppercase()
    }
    fn is(&self, w: &str) -> bool {
        self.text.eq_ignore_ascii_case(w)
    }
    fn wordish(&self) -> bool {
        matches!(self.kind, TokenKind::Ident | TokenKind::QuotedIdent | TokenKind::Keyword | TokenKind::Type | TokenKind::Function)
    }
}

/// Words that start a command: never named.
const COMMANDS: &[&str] = &[
    "SET", "SHOW", "BEGIN", "COMMIT", "ROLLBACK", "START", "END", "USE", "SAVEPOINT", "RELEASE", "ABORT", "DESCRIBE", "DESC", "PROMPT",
    "SPOOL", "COLUMN", "CONNECT", "DISCONNECT", "DELIMITER", "LISTEN", "UNLISTEN", "RESET", "DISCARD", "CHECKPOINT", "LOCK", "UNLOCK",
    "WHENEVER", "DEFINE", "UNDEFINE", "VARIABLE", "PAUSE", "EXIT", "QUIT", "HELP", "STATUS", "SOURCE",
];

/// Columns whose value reads as a kind of row: `status = 'failed'` → "failed".
fn is_state_column(col: &str) -> bool {
    let c = col.to_ascii_lowercase();
    ["status", "state", "type", "kind", "category", "level", "role", "tier", "plan", "priority", "stage", "phase"].contains(&c.as_str())
        || c.ends_with("_status")
        || c.ends_with("_state")
        || c.ends_with("_type")
}

/// States that mean "finished": `status <> 'closed'` reads "still open".
const FINISHED: &[&str] = &["closed", "done", "completed", "complete", "resolved", "finished", "cancelled", "canceled", "archived"];

/// `order_items` → "order items"; `"Line Items"` → "line items".
/// "an" before a vowel ("an amount", "an email"), else "a" ("a label").
fn article(word: &str) -> &'static str {
    if word.trim_start().chars().next().is_some_and(|c| "aeiouAEIOU".contains(c)) { "an" } else { "a" }
}

fn words_of(ident: &str) -> String {
    let s = ident.trim_matches(|c| c == '"' || c == '`' || c == '[' || c == ']');
    let mut out = String::new();
    let mut prev_lower = false;
    for c in s.chars() {
        if c == '_' || c == '-' {
            out.push(' ');
            prev_lower = false;
            continue;
        }
        // camelCase splits too.
        if c.is_uppercase() && prev_lower {
            out.push(' ');
        }
        prev_lower = c.is_lowercase() || c.is_ascii_digit();
        out.extend(c.to_lowercase());
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A plural table name as one row: "orders" → "order", "categories" → "category".
fn singular(noun: &str) -> String {
    if let Some(stem) = noun.strip_suffix("ies") {
        format!("{stem}y")
    } else if noun.ends_with("sses") || noun.ends_with("xes") || noun.ends_with("ches") || noun.ends_with("shes") {
        noun[..noun.len() - 2].to_string()
    } else if noun.ends_with('s') && !noun.ends_with("ss") && !noun.ends_with("us") {
        noun[..noun.len() - 1].to_string()
    } else {
        noun.to_string()
    }
}

/// The text of a string literal without its quotes.
fn literal(t: &Tok) -> Option<String> {
    (t.kind == TokenKind::String).then(|| {
        let s = t.text;
        let s = s.trim_start_matches(['E', 'e', 'N', 'n']);
        s.trim_matches(|c| c == '\'' || c == '"').replace("''", "'")
    })
}

/// The statement's significant tokens (no whitespace or comments), after
/// any leading comment lines (`REM` included).
fn tokens(sql: &str, engine: Engine) -> Vec<Tok<'_>> {
    let start = code_start(sql, 0, engine);
    let src = &sql[start..];
    sql::lex(src, engine.dialect().lex_rules())
        .into_iter()
        .filter(|t| !matches!(t.kind, TokenKind::Whitespace | TokenKind::Comment))
        .map(|t| Tok { kind: t.kind, text: &src[t.start..t.end] })
        .collect()
}

/// The index past the parenthesised group opening at `i` (or `i + 1`).
fn skip_parens(ts: &[Tok], i: usize) -> usize {
    if ts.get(i).is_none_or(|t| t.text != "(") {
        return i + 1;
    }
    let mut depth = 0i32;
    for (j, t) in ts.iter().enumerate().skip(i) {
        match t.text {
            "(" => depth += 1,
            ")" => {
                depth -= 1;
                if depth == 0 {
                    return j + 1;
                }
            }
            _ => {}
        }
    }
    ts.len()
}

/// The top-level index of the first of `words` at or after `from` (depth 0).
fn find_top(ts: &[Tok], from: usize, words: &[&str]) -> Option<usize> {
    let mut depth = 0i32;
    for (i, t) in ts.iter().enumerate().skip(from) {
        match t.text {
            "(" => depth += 1,
            ")" => depth -= 1,
            _ if depth == 0 && words.iter().any(|w| t.is(w)) => return Some(i),
            _ => {}
        }
    }
    None
}

/// A possibly qualified name at `i`: its last part and the index past it.
fn qualified(ts: &[Tok], mut i: usize) -> Option<(String, usize)> {
    const NOT_NAMES: &[&str] = &["SELECT", "WHERE", "SET", "VALUES", "ON", "USING", "LATERAL", "ONLY", "TABLE", "DEFAULT", "IF", "NOT", "EXISTS"];
    while ts.get(i).is_some_and(|t| t.is("ONLY") || t.is("LATERAL") || t.is("TABLE") || t.is("IF") || t.is("NOT") || t.is("EXISTS")) {
        i += 1;
    }
    let t = ts.get(i)?;
    if !t.wordish() || NOT_NAMES.contains(&t.up().as_str()) {
        return None;
    }
    let mut last = t.text;
    i += 1;
    while ts.get(i).is_some_and(|t| t.text == ".") && ts.get(i + 1).is_some_and(|t| t.wordish()) {
        last = ts[i + 1].text;
        i += 2;
    }
    Some((words_of(last), i))
}

/// The tables after the FROM at `from` (the first, then joined ones).
fn from_tables(ts: &[Tok], from: usize) -> (Option<String>, Vec<String>) {
    let mut main = None;
    let mut joined = Vec::new();
    let end = find_top(ts, from + 1, &["WHERE", "GROUP", "ORDER", "HAVING", "LIMIT", "UNION", "INTERSECT", "EXCEPT", "MINUS", "FETCH", "WINDOW", "OFFSET"]).unwrap_or(ts.len());
    if let Some((name, _)) = qualified(ts, from + 1).filter(|_| ts.get(from + 1).is_some_and(|t| t.text != "(")) {
        main = Some(name);
    } else if ts.get(from + 1).is_some_and(|t| t.text == "(") {
        // A derived table: its own FROM names the table.
        main = find_top(&ts[from + 2..], 0, &["FROM"]).and_then(|j| from_tables(ts, from + 2 + j).0);
    }
    let mut depth = 0i32;
    let mut i = from + 1;
    while i < end {
        match ts[i].text {
            "(" => depth += 1,
            ")" => depth -= 1,
            _ if depth == 0 && ts[i].is("JOIN") => {
                if let Some((name, _)) = qualified(ts, i + 1) {
                    if Some(&name) != main.as_ref() && !joined.contains(&name) {
                        joined.push(name);
                    }
                }
            }
            _ => {}
        }
        i += 1;
    }
    (main, joined)
}

/// What a WHERE clause says, as words.
#[derive(Default, Debug)]
struct Filter {
    /// Before the noun: "failed", "approved".
    adjectives: Vec<String>,
    /// After the noun: "for DE", "still open", "not shipped".
    after: Vec<String>,
    /// "in the last 30 days", "this month", "older than 90 days".
    time: Option<String>,
    /// `id = 5`.
    id: Option<String>,
    /// A condition that said nothing readable: its column.
    other: Option<String>,
}

/// Plural `unit` for `n`: ("day", 30) → "30 days", ("day", 1) → "day".
fn span(n: &str, unit: &str) -> String {
    let unit = unit.trim_end_matches('s').to_ascii_lowercase();
    if n == "1" { unit } else { format!("{n} {unit}s") }
}

/// A time phrase in one condition, if it compares with the current time.
fn time_phrase(c: &[Tok]) -> Option<String> {
    let has = |w: &str| c.iter().any(|t| t.is(w));
    let now = ["NOW", "CURRENT_DATE", "CURRENT_TIMESTAMP", "SYSDATE", "SYSTIMESTAMP", "CURDATE", "GETDATE", "LOCALTIMESTAMP", "UTC_TIMESTAMP"]
        .iter()
        .any(|w| has(w));
    if !now {
        return None;
    }
    let older = c.iter().any(|t| t.text == "<" || t.text == "<=");
    // date_trunc('month', now()) / trunc(sysdate, 'MM'): this month.
    if let Some(unit) = c.iter().filter_map(literal).map(|s| s.to_ascii_lowercase()).find_map(|s| match s.as_str() {
        "month" | "mm" | "mon" => Some("month"),
        "week" | "iw" | "ww" => Some("week"),
        "year" | "yyyy" | "yy" => Some("year"),
        "quarter" | "q" => Some("quarter"),
        "day" | "dd" => Some("day"),
        _ => None,
    }) && !has("INTERVAL")
    {
        return Some(if unit == "day" { "today".into() } else if older { format!("before this {unit}") } else { format!("this {unit}") });
    }
    // interval '30 days' (PostgreSQL), interval 30 day (MySQL), interval '7' day (Oracle).
    if let Some(i) = c.iter().position(|t| t.is("INTERVAL")) {
        let (n, unit) = match (c.get(i + 1), c.get(i + 2)) {
            (Some(a), b) if a.kind == TokenKind::String => {
                let s = literal(a).unwrap_or_default();
                let mut parts = s.split_whitespace();
                match (parts.next(), parts.next()) {
                    (Some(n), Some(u)) => (n.to_string(), u.to_string()),
                    (Some(n), None) => (n.to_string(), b.map(|t| t.text.to_string()).unwrap_or_else(|| "day".into())),
                    _ => return None,
                }
            }
            (Some(a), Some(b)) if a.kind == TokenKind::Number => (a.text.to_string(), b.text.to_string()),
            _ => return None,
        };
        let s = span(&n, &unit);
        return Some(if older { format!("older than {}", if n == "1" { format!("a {s}") } else { s }) } else { format!("in the last {s}") });
    }
    // sysdate - 30, current_date - 7: days.
    if let Some(n) = c.windows(2).find(|w| w[0].text == "-" && w[1].kind == TokenKind::Number).map(|w| w[1].text) {
        let s = span(n, "day");
        return Some(if older { format!("older than {s}") } else { format!("in the last {s}") });
    }
    if c.iter().any(|t| t.text == ">=" || t.text == ">") && (has("CURRENT_DATE") || has("CURDATE")) {
        return Some(if older { "before today".into() } else { "today".into() });
    }
    None
}

/// Reads one condition (a part of WHERE between top-level ANDs).
fn read_condition(c: &[Tok], f: &mut Filter) {
    if let Some(t) = time_phrase(c) {
        f.time.get_or_insert(t);
        return;
    }
    // The column: the last part of a leading qualified name.
    let mut i = 0;
    while c.get(i).is_some_and(|t| t.text == "(" || t.is("NOT")) {
        i += 1;
    }
    let negated = c.first().is_some_and(|t| t.is("NOT"));
    let Some((col, j)) = qualified(c, i) else { return };
    let raw_col = col.replace(' ', "_");
    let op = c.get(j).map(|t| t.up()).unwrap_or_default();
    let next = c.get(j + 1);
    match op.as_str() {
        "=" | "<>" | "!=" | "^=" => {
            let eq = op == "=" && !negated;
            if let Some(lit) = next.and_then(literal) {
                let words = words_of(&lit);
                if is_state_column(&raw_col) || (lit.len() <= 20 && !lit.contains(' ') && lit.chars().all(|c| c.is_lowercase() || c == '_')) {
                    if eq {
                        f.adjectives.push(words);
                    } else if FINISHED.contains(&words.as_str()) {
                        f.after.push("still open".into());
                    } else {
                        f.after.push(format!("not {words}"));
                    }
                } else if eq {
                    f.after.push(format!("for {lit}"));
                } else {
                    f.after.push(format!("not for {lit}"));
                }
            } else if let Some(n) = next.filter(|t| t.kind == TokenKind::Number) {
                if eq && raw_col == "id" {
                    f.id = Some(n.text.to_string());
                } else if eq {
                    f.after.push(format!("with {col} {}", n.text));
                } else {
                    f.other.get_or_insert(col);
                }
            } else if let Some(b) = next.filter(|t| t.is("TRUE") || t.is("FALSE")) {
                let word = words_of(raw_col.trim_start_matches("is_").trim_start_matches("has_"));
                if eq == b.is("TRUE") { f.adjectives.push(word) } else { f.after.push(format!("not {word}")) }
            } else {
                f.other.get_or_insert(col);
            }
        }
        "IS" => {
            let not = c.get(j + 1).is_some_and(|t| t.is("NOT")) != negated;
            let null = c.iter().skip(j + 1).any(|t| t.is("NULL"));
            if !null {
                f.other.get_or_insert(col);
                return;
            }
            // closed_at IS NULL: still open; shipped_at IS NOT NULL: shipped.
            let stem = raw_col.strip_suffix("_at").or_else(|| raw_col.strip_suffix("_on")).or_else(|| raw_col.strip_suffix("_date"));
            match (stem, not) {
                (Some(s), false) if FINISHED.contains(&s) || s == "ended" || s == "cancelled" => f.after.push("still open".into()),
                (Some(s), false) => f.after.push(format!("not yet {}", words_of(s))),
                (Some(s), true) => f.adjectives.push(words_of(s)),
                (None, false) => f.after.push(format!("with no {col}")),
                // "with an amount", "with a label" (QA build 5: "a amount").
                (None, true) => f.after.push(format!("with {} {col}", article(&col))),
            }
        }
        "IN" if next.is_some_and(|t| t.text == "(") => {
            let lits: Vec<String> = c.iter().skip(j + 2).take_while(|t| t.text != ")").filter_map(literal).map(|l| words_of(&l)).collect();
            if lits.len() == 2 && !negated {
                f.adjectives.push(format!("{} or {}", lits[0], lits[1]));
            } else if lits.len() == 1 && !negated {
                f.adjectives.push(lits[0].clone());
            } else {
                f.other.get_or_insert(col);
            }
        }
        "LIKE" | "ILIKE" => {
            if let Some(lit) = next.and_then(literal) {
                let core = lit.trim_matches('%').to_string();
                if !core.is_empty() && !core.contains('%') && !core.contains('_') {
                    f.after.push(format!("matching {core}"));
                    return;
                }
            }
            f.other.get_or_insert(col);
        }
        _ => {
            f.other.get_or_insert(col);
        }
    }
}

/// The WHERE clause from `at` (the WHERE token) to its end, read.
fn read_where(ts: &[Tok], at: Option<usize>) -> Filter {
    let mut f = Filter::default();
    let Some(w) = at else { return f };
    let end = find_top(ts, w + 1, &["GROUP", "ORDER", "HAVING", "LIMIT", "UNION", "INTERSECT", "EXCEPT", "MINUS", "FETCH", "RETURNING", "OFFSET", "FOR"])
        .unwrap_or(ts.len());
    let body: Vec<Tok> = ts[w + 1..end].iter().copied().filter(|t| t.kind != TokenKind::Semicolon && t.kind != TokenKind::SlashLine).collect();
    // Top-level ANDs split conditions; BETWEEN's AND belongs to it.
    let mut depth = 0i32;
    let mut start = 0;
    let mut between = false;
    for (i, t) in body.iter().enumerate() {
        match t.text {
            "(" => depth += 1,
            ")" => depth -= 1,
            _ if depth == 0 && t.is("BETWEEN") => between = true,
            _ if depth == 0 && t.is("AND") => {
                if between {
                    between = false;
                } else {
                    read_condition(&body[start..i], &mut f);
                    start = i + 1;
                }
            }
            _ => {}
        }
    }
    if start < body.len() {
        read_condition(&body[start..], &mut f);
    }
    f
}

/// GROUP BY's columns, as words ("country", "status and month").
fn group_by(ts: &[Tok], at: Option<usize>) -> Option<String> {
    let g = at?;
    if !ts.get(g + 1).is_some_and(|t| t.is("BY")) {
        return None;
    }
    let end = find_top(ts, g + 2, &["HAVING", "ORDER", "LIMIT", "UNION", "FETCH", "WINDOW", "OFFSET"]).unwrap_or(ts.len());
    let mut cols = Vec::new();
    let mut depth = 0i32;
    let mut item: Vec<Tok> = Vec::new();
    let flush = |item: &mut Vec<Tok>, cols: &mut Vec<String>| {
        // A plain column (maybe qualified): its last part. An expression:
        // the column inside it (`date_trunc('month', created_at)` → month).
        let words: Vec<&Tok> = item.iter().filter(|t| t.kind == TokenKind::Ident || t.kind == TokenKind::QuotedIdent).collect();
        let unit = item.iter().filter_map(literal).find(|l| ["day", "week", "month", "year", "quarter", "hour"].contains(&l.to_ascii_lowercase().as_str()));
        let word = match (unit, words.last()) {
            (Some(u), _) => Some(u.to_ascii_lowercase()),
            (None, Some(w)) => Some(words_of(w.text)),
            (None, None) => item.iter().find(|t| t.kind == TokenKind::Number).map(|n| format!("column {}", n.text)),
        };
        if let Some(w) = word.filter(|w| !cols.contains(w)) {
            cols.push(w);
        }
        item.clear();
    };
    for t in &ts[g + 2..end] {
        match t.text {
            "(" => depth += 1,
            ")" => depth -= 1,
            "," if depth == 0 => {
                flush(&mut item, &mut cols);
                continue;
            }
            _ => {}
        }
        if t.kind != TokenKind::Semicolon {
            item.push(*t);
        }
    }
    flush(&mut item, &mut cols);
    match cols.len() {
        0 => None,
        1 => Some(cols.remove(0)),
        _ => {
            let last = cols.pop().unwrap_or_default();
            Some(format!("{} and {last}", cols.join(", ")))
        }
    }
}

/// What the select list says when it is about one aggregate: its alias or
/// column ("revenue"), or "count" for `count(*)`.
fn aggregate_head(ts: &[Tok], select: usize, from: usize) -> Option<String> {
    let list = &ts[select + 1..from];
    const AGG: &[&str] = &["COUNT", "SUM", "AVG", "MIN", "MAX", "STDDEV", "VARIANCE", "MEDIAN"];
    // Split the list at top-level commas.
    let mut items: Vec<&[Tok]> = Vec::new();
    let (mut depth, mut start) = (0i32, 0);
    for (i, t) in list.iter().enumerate() {
        match t.text {
            "(" => depth += 1,
            ")" => depth -= 1,
            "," if depth == 0 => {
                items.push(&list[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    items.push(&list[start..]);
    let aggs: Vec<&[Tok]> = items.iter().copied().filter(|it| it.first().is_some_and(|t| AGG.iter().any(|a| t.is(a)))).collect();
    if aggs.len() != 1 {
        return None;
    }
    let it = aggs[0];
    let fname = it[0].up();
    let close = skip_parens(it, 1);
    // An alias names it best: `sum(amount) as revenue`.
    let alias = match it.get(close) {
        Some(t) if t.is("AS") => it.get(close + 1),
        Some(t) if t.kind == TokenKind::Ident || t.kind == TokenKind::QuotedIdent => Some(t),
        _ => None,
    };
    if let Some(a) = alias {
        return Some(words_of(a.text));
    }
    let inner: Vec<&Tok> = it.get(2..close.saturating_sub(1).max(2)).unwrap_or_default().iter().filter(|t| t.kind == TokenKind::Ident || t.kind == TokenKind::QuotedIdent).collect();
    match (fname.as_str(), inner.last()) {
        ("COUNT", _) => Some("count".into()),
        ("SUM", Some(c)) => Some(format!("total {}", words_of(c.text))),
        ("AVG", Some(c)) => Some(format!("average {}", words_of(c.text))),
        ("MIN", Some(c)) => Some(format!("lowest {}", words_of(c.text))),
        ("MAX", Some(c)) => Some(format!("highest {}", words_of(c.text))),
        _ => None,
    }
}

/// The noun phrase for rows of `table` as `f` filters them:
/// "approved refunds", "orders still open", "order 5".
fn rows_phrase(table: &str, f: &Filter) -> String {
    if let Some(id) = &f.id {
        return format!("{} {id}", singular(table));
    }
    let mut parts: Vec<String> = f.adjectives.clone();
    parts.push(table.to_string());
    parts.extend(f.after.iter().cloned());
    if f.adjectives.is_empty() && f.after.is_empty() && f.time.is_none()
        && let Some(col) = &f.other
    {
        parts.push(format!("by {col}"));
    }
    parts.join(" ")
}

/// Sentence case, one line, at most [`MAX_CHARS`] (cut at a word), no
/// trailing punctuation.
fn finish(s: String) -> Option<String> {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let s = s.replace(" ,", ",");
    let mut out = String::new();
    for word in s.split(' ') {
        let next = if out.is_empty() { word.to_string() } else { format!("{out} {word}") };
        if next.chars().count() > MAX_CHARS {
            if out.is_empty() {
                out = word.chars().take(MAX_CHARS).collect();
            }
            break;
        }
        out = next;
    }
    let out = out.trim_end_matches(|c: char| c == '.' || c == ',' || c == ';' || c == ':' || c.is_whitespace()).to_string();
    // A cut that ends on a joining word reads unfinished.
    let mut words: Vec<&str> = out.split(' ').collect();
    while words.len() > 1 && ["by", "and", "or", "of", "in", "the", "for", "with", "to", "from", "on", "as", "not", "a"].contains(&words[words.len() - 1]) {
        words.pop();
    }
    let out = words.join(" ").trim_end_matches(',').to_string();
    let mut chars = out.chars();
    let first = chars.next()?;
    Some(first.to_uppercase().chain(chars).collect())
}

/// A name for a SELECT whose top-level SELECT is at `sel`.
fn name_select(ts: &[Tok], sel: usize) -> Option<String> {
    let Some(from) = find_top(ts, sel + 1, &["FROM"]) else {
        // `select 1`, `select now()`: a value, not rows.
        let what = ts.get(sel + 1).filter(|t| t.wordish()).map(|t| words_of(t.text));
        return Some(match what {
            Some(w) if ts.get(sel + 2).is_some_and(|t| t.text == "(") => format!("Value of {w}"),
            _ => "Value".into(),
        });
    };
    let (main, joined) = from_tables(ts, from);
    let table = main?;
    if table == "dual" {
        return Some(match ts.get(sel + 1).filter(|t| t.wordish()) {
            Some(t) => format!("Value of {}", words_of(t.text)),
            None => "Value".into(),
        });
    }
    let f = read_where(ts, find_top(ts, from + 1, &["WHERE"]));
    let group = group_by(ts, find_top(ts, from + 1, &["GROUP"]));
    let rows = rows_phrase(&table, &f);
    let time = f.time.clone();
    // `count(*) … group by status` lists the rows by status: no "Count of".
    let head = aggregate_head(ts, sel, from).filter(|h| !(h == "count" && group.is_some()));
    let mut s = match head.as_deref() {
        Some("count") => format!("Count of {rows}"),
        // "Revenue by country this month".
        Some(h) if group.is_some() => {
            let mut s = h.to_string();
            if !f.adjectives.is_empty() || !f.after.is_empty() || f.id.is_some() {
                s = format!("{s} from {rows}");
            }
            s
        }
        Some(h) => format!("{h} of {rows}"),
        None => rows,
    };
    // A short list of plain columns says what is read: "Order totals in the
    // last 7 days" rather than "Orders …" for every list over that table.
    if head.is_none() && group.is_none() && f.after.is_empty() && f.id.is_none() && f.other.is_none()
        && let Some(cols) = plain_columns(ts, sel, from)
        && let Some(s) = columns_phrase(&table, &f, &cols)
    {
        return finish(s);
    }
    let extra = !f.after.is_empty() || (head.is_none() && time.is_some());
    match (head.as_deref(), &group) {
        (Some(h), Some(g)) if h != "count" => {
            s = format!("{s} by {g}");
            if let Some(t) = &time {
                s = format!("{s} {t}");
            }
        }
        (_, Some(g)) => {
            if let Some(t) = &time {
                s = format!("{s} {t}");
            }
            // "Orders still open, by status".
            s = if extra { format!("{s}, by {g}") } else { format!("{s} by {g}") };
        }
        (_, None) => {
            if let Some(t) = &time {
                s = format!("{s} {t}");
            }
        }
    }
    // A join says something only when nothing else does.
    if f.adjectives.is_empty() && f.after.is_empty() && f.time.is_none() && f.id.is_none() && f.other.is_none() && group.is_none() && head.is_none()
        && let Some(j) = joined.first()
    {
        s = format!("{s} with {j}");
    }
    finish(s)
}

/// The select list when it is 1 to 3 plain columns (`id`, `o.total`,
/// `total as amount`), as words; None for anything else (`*`, expressions,
/// DISTINCT), which keeps the table-only name.
fn plain_columns(ts: &[Tok], select: usize, from: usize) -> Option<Vec<String>> {
    let list = ts.get(select + 1..from)?;
    let mut items: Vec<&[Tok]> = Vec::new();
    let mut start = 0;
    for (i, t) in list.iter().enumerate() {
        if t.text == "," {
            items.push(&list[start..i]);
            start = i + 1;
        }
    }
    items.push(&list[start..]);
    if items.is_empty() || items.len() > 3 {
        return None;
    }
    let ident = |t: &Tok| matches!(t.kind, TokenKind::Ident | TokenKind::QuotedIdent);
    let column = |t: &Tok| ident(t) || (t.kind == TokenKind::Keyword && !NOT_COLUMNS.iter().any(|w| t.is(w)));
    let mut out = Vec::new();
    for it in items {
        // `col`, or `t.col`: the column is the last name.
        let (col, rest) = match it {
            [c, r @ ..] if column(c) && r.first().is_none_or(|t| t.text != ".") => (c, r),
            [q, dot, c, r @ ..] if ident(q) && dot.text == "." && column(c) => (c, r),
            _ => return None,
        };
        // An alias names it best.
        let name = match rest {
            [] => col,
            [a] if ident(a) => a,
            [as_, a] if as_.is("AS") && (ident(a) || a.kind == TokenKind::Keyword) => a,
            _ => return None,
        };
        out.push(words_of(name.text));
    }
    Some(out)
}

/// Keywords that start a select list, not a column.
const NOT_COLUMNS: &[&str] = &["DISTINCT", "ALL", "TOP", "UNIQUE", "STRAIGHT_JOIN", "SQL_CALC_FOUND_ROWS", "SQL_NO_CACHE", "HIGH_PRIORITY", "FROM", "CASE", "NULL", "TRUE", "FALSE"];

/// "Order ids and totals, last 7 days": the row's noun and its columns, then
/// the time. None when it would not fit in a name.
fn columns_phrase(table: &str, f: &Filter, cols: &[String]) -> Option<String> {
    let row = singular(table);
    let mut words: Vec<String> = Vec::new();
    for c in cols {
        // `order_id` on orders is the order's id.
        let c = c.strip_prefix(&format!("{row} ")).unwrap_or(c);
        let w = plural_column(c);
        if !words.contains(&w) {
            words.push(w);
        }
    }
    let list = match words.as_slice() {
        [a] => a.clone(),
        [a, b] => format!("{a} and {b}"),
        [a, b, c] => format!("{a}, {b} and {c}"),
        _ => return None,
    };
    let mut parts: Vec<String> = f.adjectives.clone();
    parts.push(row);
    parts.push(list);
    let mut s = parts.join(" ");
    if let Some(t) = &f.time {
        s = if words.len() == 1 { format!("{s} {t}") } else { format!("{s}, {}", t.strip_prefix("in the ").unwrap_or(t)) };
    }
    (s.chars().count() <= MAX_CHARS).then_some(s)
}

/// A column's words as a plural: "total" → "totals", "status" → "statuses",
/// "created at" → "created times".
fn plural_column(words: &str) -> String {
    if let Some(stem) = words.strip_suffix(" at").or_else(|| words.strip_suffix(" on")) {
        return format!("{stem} times");
    }
    let w = words;
    if w.ends_with('s') || w.ends_with('x') || w.ends_with('z') || w.ends_with("ch") || w.ends_with("sh") {
        format!("{w}es")
    } else if let Some(stem) = w.strip_suffix('y')
        && !stem.ends_with(['a', 'e', 'i', 'o', 'u'])
    {
        format!("{stem}ies")
    } else {
        format!("{w}s")
    }
}

/// "this month" → "this month’s" (before a noun); other times go after.
fn possessive(time: &str) -> Option<String> {
    (time.starts_with("this ") || time == "today").then(|| format!("{time}\u{2019}s"))
}

fn name_update(ts: &[Tok]) -> Option<String> {
    let (table, after) = qualified(ts, 1)?;
    let set = find_top(ts, after, &["SET"])?;
    let f = read_where(ts, find_top(ts, set + 1, &["WHERE"]));
    let set_end = find_top(ts, set + 1, &["WHERE", "FROM", "RETURNING"]).unwrap_or(ts.len());
    // The assignments: column = value.
    let mut assigns: Vec<(String, Option<String>)> = Vec::new();
    let mut i = set + 1;
    while i < set_end {
        if let Some((col, j)) = qualified(ts, i)
            && ts.get(j).is_some_and(|t| t.text == "=")
        {
            let lit = ts.get(j + 1).and_then(literal).filter(|_| ts.get(j + 2).is_none_or(|t| t.text == "," || j + 2 >= set_end));
            let b = ts.get(j + 1).filter(|t| t.is("TRUE") || t.is("FALSE")).map(|t| t.text.to_ascii_lowercase());
            assigns.push((col, lit.map(|l| words_of(&l)).or(b.map(|b| format!("={b}")))));
            // Past this assignment's value.
            let mut depth = 0i32;
            i = j + 1;
            while i < set_end {
                match ts[i].text {
                    "(" => depth += 1,
                    ")" => depth -= 1,
                    "," if depth == 0 => break,
                    _ => {}
                }
                i += 1;
            }
        }
        i += 1;
    }
    let rows = rows_phrase(&table, &f);
    let (pre, post) = match f.time.as_deref() {
        Some(t) => match possessive(t) {
            Some(p) => (format!("{p} "), String::new()),
            None => (String::new(), format!(" {t}")),
        },
        None => (String::new(), String::new()),
    };
    let s = match assigns.as_slice() {
        // "Mark this month’s paid orders as closed".
        [(col, Some(v))] if is_state_column(&col.replace(' ', "_")) && !v.starts_with('=') => format!("Mark {pre}{rows}{post} as {v}"),
        [(col, Some(v))] if v == "=true" => format!("Mark {pre}{rows}{post} as {}", words_of(col.trim_start_matches("is "))),
        [(col, Some(v))] if v == "=false" => format!("Mark {pre}{rows}{post} as not {}", words_of(col.trim_start_matches("is "))),
        [(col, Some(v))] if !v.starts_with('=') => format!("Set {col} to {v} on {pre}{rows}{post}"),
        [(col, _)] => format!("Update {col} on {pre}{rows}{post}"),
        [(a, _), (b, _)] => format!("Update {a} and {b} on {pre}{rows}{post}"),
        _ => format!("Update {pre}{rows}{post}"),
    };
    finish(s)
}

fn name_delete(ts: &[Tok]) -> Option<String> {
    let from = if ts.get(1).is_some_and(|t| t.is("FROM")) { 1 } else { 0 };
    let (table, after) = qualified(ts, from + 1)?;
    let f = read_where(ts, find_top(ts, after, &["WHERE"]));
    let mut s = format!("Delete {}", rows_phrase(&table, &f));
    if let Some(t) = &f.time {
        s = format!("{s} {t}");
    }
    if find_top(ts, after, &["WHERE"]).is_none() {
        s = format!("Delete all {table}");
    }
    finish(s)
}

fn name_insert(ts: &[Tok]) -> Option<String> {
    let into = find_top(ts, 1, &["INTO"])?;
    let (table, after) = qualified(ts, into + 1)?;
    if let Some(sel) = find_top(ts, after, &["SELECT"])
        && let Some(from) = find_top(ts, sel + 1, &["FROM"])
        && let (Some(src), _) = from_tables(ts, from)
    {
        return finish(format!("Copy {src} into {table}"));
    }
    let rows = find_top(ts, after, &["VALUES"]).map(|v| {
        let mut n = 0;
        let mut i = v + 1;
        while ts.get(i).is_some_and(|t| t.text == "(") {
            n += 1;
            i = skip_parens(ts, i);
            if ts.get(i).is_some_and(|t| t.text == ",") {
                i += 1;
            }
        }
        n
    });
    finish(match rows {
        Some(1) => format!("Add one {}", singular(&table)),
        Some(n) if n > 1 => format!("Add {n} {table}"),
        _ => format!("Add {table}"),
    })
}

/// The object kind and name after CREATE/DROP/ALTER/TRUNCATE.
fn name_ddl(ts: &[Tok], verb: &str) -> Option<String> {
    let mut i = 1;
    // OR REPLACE, TEMPORARY, UNIQUE, MATERIALIZED, GLOBAL, …
    const SKIP: &[&str] = &["OR", "REPLACE", "TEMPORARY", "TEMP", "UNIQUE", "GLOBAL", "LOCAL", "UNLOGGED", "EDITIONABLE", "NONEDITIONABLE", "FORCE", "CONCURRENTLY", "PUBLIC"];
    while ts.get(i).is_some_and(|t| SKIP.iter().any(|w| t.is(w))) {
        i += 1;
    }
    let mut kind = words_of(ts.get(i)?.text);
    if kind == "materialized" || kind == "package" && ts.get(i + 1).is_some_and(|t| t.is("BODY")) {
        i += 1;
        kind = format!("{kind} {}", words_of(ts[i].text));
    }
    if verb == "TRUNCATE" {
        let start = if ts.get(1).is_some_and(|t| t.is("TABLE")) { 2 } else { 1 };
        return finish(format!("Empty {}", qualified(ts, start)?.0));
    }
    let (name, after) = qualified(ts, i + 1)?;
    if kind == "index" {
        if let Some(on) = find_top(ts, after, &["ON"])
            && let Some((table, _)) = qualified(ts, on + 1)
        {
            return finish(if verb == "CREATE" { format!("Create index on {table}") } else { format!("Change index on {table}") });
        }
    }
    let s = match verb {
        "CREATE" => format!("Create {kind} {name}"),
        "DROP" => format!("Drop {kind} {name}"),
        _ => {
            // ALTER TABLE t ADD [COLUMN] c / DROP COLUMN c / RENAME …
            let act = ts.get(after).map(|t| t.up()).unwrap_or_default();
            let col = |k: usize| {
                let k = if ts.get(k).is_some_and(|t| t.is("COLUMN")) { k + 1 } else { k };
                qualified(ts, k).map(|c| c.0)
            };
            match act.as_str() {
                "ADD" if ts.get(after + 1).is_some_and(|t| t.is("CONSTRAINT") || t.is("PRIMARY") || t.is("FOREIGN") || t.is("INDEX") || t.is("UNIQUE")) => {
                    format!("Add a constraint to {name}")
                }
                "ADD" => col(after + 1).map(|c| format!("Add {c} to {name}")).unwrap_or_else(|| format!("Change {kind} {name}")),
                "DROP" => col(after + 1).map(|c| format!("Drop {c} from {name}")).unwrap_or_else(|| format!("Change {kind} {name}")),
                "RENAME" => format!("Rename {kind} {name}"),
                _ => format!("Change {kind} {name}"),
            }
        }
    };
    finish(s)
}

/// The name of the first statement inside a DO block's body (`DO $$ BEGIN
/// UPDATE t … END $$`): what it does, before its own BEGIN's statements.
fn do_block_first(sql: &str, engine: Engine) -> Option<String> {
    let upper = sql.to_ascii_uppercase();
    let begin = upper.find("BEGIN")? + "BEGIN".len();
    let rest = &sql[begin..];
    let end = rest.find(';').unwrap_or(rest.len());
    let first = rest[..end].trim();
    if first.is_empty() || first.to_ascii_uppercase().starts_with("DO") {
        return None;
    }
    generate(first, engine)
}

/// A name from the SQL: verb + main table + filter, join or grouping
/// words, in sentence case, at most 48 characters, no trailing period.
/// None for commands (SET, SHOW, BEGIN, `\d`, …) and for SQL it can't read.
/// Deterministic and local only.
pub fn generate(sql: &str, engine: Engine) -> Option<String> {
    let start = code_start(sql, 0, engine);
    let body = sql[start..].trim();
    // psql's backslash commands; SQL*Plus `@script`.
    if body.is_empty() || body.starts_with('\\') || body.starts_with('@') {
        return None;
    }
    let ts = tokens(sql, engine);
    let first = ts.iter().find(|t| t.text != "(")?;
    let verb = first.up();
    if COMMANDS.contains(&verb.as_str()) {
        return None;
    }
    // ALTER SESSION (Oracle) and ALTER SYSTEM are settings.
    if verb == "ALTER" && ts.get(1).is_some_and(|t| t.is("SESSION") || t.is("SYSTEM")) {
        return None;
    }
    // Oracle's DECLARE … BEGIN … END block; MySQL `XA`, `FLUSH`, `KILL`.
    if ["XA", "FLUSH", "KILL", "PURGE", "OPTIMIZE"].contains(&verb.as_str()) {
        return None;
    }
    let lead = ts.iter().position(|t| t.text != "(").unwrap_or(0);
    let ts = &ts[lead..];
    match verb.as_str() {
        "SELECT" => name_select(ts, 0),
        "WITH" => {
            // The main statement after the CTEs.
            let mut i = 1;
            if ts.get(i).is_some_and(|t| t.is("RECURSIVE")) {
                i += 1;
            }
            loop {
                let as_at = find_top(ts, i, &["AS"])?;
                let mut j = as_at + 1;
                while ts.get(j).is_some_and(|t| t.is("NOT") || t.is("MATERIALIZED")) {
                    j += 1;
                }
                j = skip_parens(ts, j);
                if ts.get(j).is_some_and(|t| t.text == ",") {
                    i = j + 1;
                    continue;
                }
                let rest = &ts[j..];
                let v = rest.first()?.up();
                return match v.as_str() {
                    "SELECT" => name_select(rest, 0),
                    "UPDATE" => name_update(rest),
                    "DELETE" => name_delete(rest),
                    "INSERT" => name_insert(rest),
                    _ => None,
                };
            }
        }
        "UPDATE" => name_update(ts),
        "DELETE" => name_delete(ts),
        "INSERT" | "REPLACE" | "UPSERT" => name_insert(ts),
        "MERGE" => {
            let into = find_top(ts, 1, &["INTO"]).unwrap_or(0);
            let (t, after) = qualified(ts, into + 1)?;
            let src = find_top(ts, after, &["USING"]).and_then(|u| qualified(ts, u + 1)).map(|s| s.0);
            finish(match src {
                Some(s) => format!("Merge {s} into {t}"),
                None => format!("Merge into {t}"),
            })
        }
        "CREATE" | "DROP" | "ALTER" | "TRUNCATE" => name_ddl(ts, &verb),
        "EXPLAIN" => {
            let mut i = 1;
            while ts.get(i).is_some_and(|t| t.is("ANALYZE") || t.is("VERBOSE") || t.is("PLAN") || t.is("FOR") || t.text == "(") {
                i = if ts[i].text == "(" { skip_parens(ts, i) } else { i + 1 };
            }
            let inner: String = ts[i..].iter().map(|t| t.text).collect::<Vec<_>>().join(" ");
            let n = generate(&inner, engine)?;
            let mut c = n.chars();
            let lower: String = c.next().map(|f| f.to_lowercase().chain(c).collect()).unwrap_or_default();
            finish(format!("Plan for {lower}"))
        }
        "CALL" | "EXEC" | "EXECUTE" => finish(format!("Run {}", qualified(ts, 1)?.0)),
        "GRANT" | "REVOKE" => {
            let on = find_top(ts, 1, &["ON"]);
            let what = on.and_then(|o| qualified(ts, o + 1)).map(|q| q.0);
            let to = find_top(ts, 1, &["TO", "FROM"]).and_then(|o| qualified(ts, o + 1)).map(|q| q.0);
            let v = if verb == "GRANT" { "Grant" } else { "Revoke" };
            finish(match (what, to) {
                (Some(w), Some(t)) => format!("{v} {w} {} {t}", if verb == "GRANT" { "to" } else { "from" }),
                (Some(w), None) => format!("{v} on {w}"),
                (None, Some(t)) => format!("{v} {} {t}", if verb == "GRANT" { "to" } else { "from" }),
                _ => v.to_string(),
            })
        }
        "VACUUM" | "ANALYZE" | "ANALYSE" | "REINDEX" | "CLUSTER" | "REFRESH" | "COMMENT" | "COPY" => {
            let mut i = 1;
            while ts.get(i).is_some_and(|t| t.is("FULL") || t.is("VERBOSE") || t.is("ANALYZE") || t.is("MATERIALIZED") || t.is("VIEW") || t.is("ON") || t.is("TABLE") || t.is("COLUMN") || t.text == "(") {
                i = if ts[i].text == "(" { skip_parens(ts, i) } else { i + 1 };
            }
            let v = words_of(&verb);
            finish(match qualified(ts, i) {
                Some((t, _)) => format!("{v} {t}"),
                None => v,
            })
        }
        "DECLARE" => finish("PL/SQL block".into()),
        // PostgreSQL's DO block: named by its first statement, never
        // "Query 1" (Phase 18 QA, bug 6).
        "DO" => finish(match do_block_first(sql, engine) {
            Some(n) => format!("{n} (DO block)"),
            None => "DO block".into(),
        }),
        "VALUES" => finish("Values".into()),
        "TABLE" => finish(qualified(ts, 1)?.0),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
