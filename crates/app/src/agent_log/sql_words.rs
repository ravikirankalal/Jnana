//! Statements in words: a statement's kind and name, what a write did, its
//! verb, table and object, whether it reads or writes, and run-time words.
//! Never shows the SQL itself.
//!
//! Not here: the row and detail built from these words (the parent
//! `agent_log.rs`), the data types (`model.rs`), list layout (`layout.rs`).

use std::time::Duration;

use jnana_db::Engine;

/// "", " twice", " 3 times".
pub(super) fn times(n: u32) -> String {
    match n {
        0 | 1 => String::new(),
        2 => " twice".into(),
        n => format!(" {n} times"),
    }
}

/// A tab as the list names it: an agent's terminal is titled "Claude Code
/// · Terminal 2", and the row's mark says who already, so "Terminal 2".
pub fn tab_label(title: &str, agent: &str) -> String {
    match title.strip_prefix(agent).and_then(|rest| rest.strip_prefix(" · ")) {
        Some(rest) if !agent.is_empty() && !rest.is_empty() => rest.to_string(),
        _ => title.to_string(),
    }
}

pub(super) fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(super) fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// Whether text is a statement (its first word an SQL verb).
pub(super) fn looks_like_sql(s: &str) -> bool {
    let word = s.split_whitespace().next().unwrap_or_default().trim_end_matches(';').to_uppercase();
    matches!(
        word.as_str(),
        "SELECT" | "WITH" | "INSERT" | "UPDATE" | "DELETE" | "MERGE" | "CREATE" | "ALTER" | "DROP" | "TRUNCATE" | "BEGIN" | "START" | "COMMIT" | "END" | "ROLLBACK" | "EXPLAIN" | "SHOW" | "SET" | "CALL" | "GRANT" | "REVOKE" | "VALUES" | "TABLE" | "DO" | "DECLARE" | "SAVEPOINT" | "DESCRIBE" | "DESC" | "USE"
    ) || s.trim_start().starts_with('\\')
}

/// The first word of `sql`, upper case, past comments and parentheses.
pub(super) fn verb(sql: &str) -> String {
    sql.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("--"))
        .flat_map(str::split_whitespace)
        .map(|w| w.trim_start_matches('(').trim_end_matches(';').to_uppercase())
        .find(|w| !w.is_empty())
        .unwrap_or_default()
}

/// The words of `sql` past comment lines, as they are.
pub(super) fn words(sql: &str) -> Vec<String> {
    sql.lines().map(str::trim).filter(|l| !l.starts_with("--")).flat_map(str::split_whitespace).map(str::to_string).collect()
}

/// An identifier as said in a sentence: unquoted, no punctuation after it.
fn ident(w: &str) -> String {
    let w = w.split(['(', ';', ',']).next().unwrap_or_default();
    w.chars().filter(|c| !matches!(c, '"' | '`' | '[' | ']')).collect()
}

/// The table a DML statement works on ("orders"), when it says one plainly.
fn dml_table(sql: &str) -> Option<String> {
    let w = words(sql);
    let up: Vec<String> = w.iter().map(|x| x.to_uppercase()).collect();
    let after = |kw: &str| up.iter().position(|x| x == kw).and_then(|i| w.get(i + 1)).map(|t| ident(t)).filter(|t| !t.is_empty() && !t.starts_with('$'));
    match up.first().map(String::as_str) {
        Some("UPDATE") => after("UPDATE").filter(|t| t.to_uppercase() != "ONLY").or_else(|| up.get(2).and_then(|_| w.get(2)).map(|t| ident(t))),
        Some("INSERT") | Some("MERGE") => after("INTO"),
        Some("DELETE") => after("FROM"),
        Some("WITH") => after("UPDATE").or_else(|| after("INTO")).or_else(|| after("FROM")),
        _ => None,
    }
}

/// A DDL statement as words: "table jnana_tt", "index orders_by_day".
fn ddl_object(sql: &str) -> Option<String> {
    let w = words(sql);
    let skip = ["OR", "REPLACE", "UNIQUE", "IF", "NOT", "EXISTS", "GLOBAL", "LOCAL", "TEMPORARY", "TEMP", "UNLOGGED", "MATERIALIZED", "CONCURRENTLY", "ONLY"];
    let mut rest = w.iter().skip(1).filter(|x| !skip.contains(&x.to_uppercase().as_str()));
    let kind = rest.next()?.to_lowercase();
    let name = rest.next().map(|n| ident(n)).filter(|n| !n.is_empty());
    Some(match name {
        Some(n) => format!("{kind} {n}"),
        None => kind,
    })
}

/// A statement's kind in words when it has no name: Jnana's generated name
/// first ("Late refunds by day"), else what it does ("Begin transaction",
/// "Update on orders", "Do block"). Never the SQL itself.
pub fn kind_words(sql: &str, engine: Engine) -> String {
    if sql.trim().is_empty() {
        return "A statement".into();
    }
    if let Some(words) = txn_control_words(sql) {
        return words.into();
    }
    // The agent's own name, written above it ("-- jnana: Delete nothing"),
    // wins over Jnana's generated one (QA P20-2: a waiting write showed
    // "Delete jnana tt 999" until answered).
    if let Some(name) = name_above(sql, engine) {
        return name;
    }
    if let Some(name) = jnana_db::names::generate(sql, engine).filter(|n| !n.trim().is_empty()) {
        return name;
    }
    let v = verb(sql);
    let rest_words = words(sql);
    match v.as_str() {
        "BEGIN" if rest_words.len() > 1 && rest_words.iter().any(|w| w.trim_end_matches(';').eq_ignore_ascii_case("END")) => "PL/SQL block".into(),
        "BEGIN" | "START" => "Begin transaction".into(),
        "COMMIT" | "END" => "Commit".into(),
        "ROLLBACK" | "ABORT" => "Roll back".into(),
        "SAVEPOINT" | "RELEASE" => "Savepoint".into(),
        "DO" => "Do block".into(),
        "DECLARE" => "PL/SQL block".into(),
        "CALL" | "EXEC" | "EXECUTE" => "Procedure call".into(),
        "SET" => "Change a setting".into(),
        "SHOW" => "Show a setting".into(),
        "USE" => "Switch database".into(),
        "DESCRIBE" | "DESC" => "Describe".into(),
        "UPDATE" | "INSERT" | "DELETE" | "MERGE" => match dml_table(sql) {
            Some(t) => format!("{} on {t}", capital(&v.to_lowercase())),
            None => capital(&v.to_lowercase()),
        },
        "CREATE" | "ALTER" | "DROP" | "TRUNCATE" => match ddl_object(sql) {
            Some(o) => format!("{} {o}", capital(&v.to_lowercase())),
            None => capital(&v.to_lowercase()),
        },
        _ if sql.trim_start().starts_with('\\') => "Client command".into(),
        "" => "A statement".into(),
        v => format!("{} statement", capital(&v.to_lowercase())),
    }
}

/// A transaction's own statement in words ("Commit", "Roll back", "Begin
/// transaction"): it is its own step, never named after the write before
/// it (QA P20-6). `None` for anything else, a PL/SQL block included.
pub fn txn_control_words(sql: &str) -> Option<&'static str> {
    let w = words(sql);
    match verb(sql).as_str() {
        "COMMIT" | "END" => Some("Commit"),
        "ROLLBACK" | "ABORT" => Some("Roll back"),
        "BEGIN" if w.len() > 1 && w.iter().any(|x| x.trim_end_matches(';').eq_ignore_ascii_case("END")) => None,
        "BEGIN" | "START" => Some("Begin transaction"),
        _ => None,
    }
}

/// Whether `sql` is one transaction-control statement and nothing else
/// (comment-only pieces aside): a batch that also writes is not.
pub(super) fn standalone_txn_control(sql: &str) -> bool {
    let statements = sql
        .split(';')
        .filter(|piece| piece.lines().map(str::trim).any(|l| !l.is_empty() && !l.starts_with("--")))
        .count();
    statements == 1 && txn_control_words(sql).is_some()
}

/// The name in a `-- jnana: …` comment right above the statement in
/// `sql`, if it has one.
pub fn name_above(sql: &str, engine: Engine) -> Option<String> {
    match jnana_db::names::above(sql, 0, engine).0 {
        jnana_db::names::Above::Jnana(name) => Some(name).filter(|n| !n.trim().is_empty()),
        _ => None,
    }
}

/// "Updated 3 rows in orders": what a write did, from its statement and
/// the rows it reported; `None` for a read.
pub(super) fn write_words(sql: &str, rows: Option<u64>) -> Option<String> {
    let v = verb(sql);
    let past = match v.as_str() {
        "UPDATE" => "Updated",
        "INSERT" => "Inserted",
        "DELETE" => "Deleted",
        "MERGE" => "Merged",
        "CREATE" => "Created",
        "ALTER" => "Altered",
        "DROP" => "Dropped",
        "TRUNCATE" => "Truncated",
        _ => return None,
    };
    if matches!(v.as_str(), "CREATE" | "ALTER" | "DROP" | "TRUNCATE") {
        return Some(match ddl_object(sql) {
            Some(o) => format!("{past} {o}"),
            None => past.to_string(),
        });
    }
    let rows = match rows {
        Some(1) => " 1 row".to_string(),
        Some(n) => format!(" {n} rows"),
        None => " rows".to_string(),
    };
    Some(match dml_table(sql) {
        Some(t) => format!("{past}{rows} in {t}"),
        None => format!("{past}{rows}"),
    })
}

/// "12.4 s", "3 ms", "1 min 4 s": the margin's run time.
pub fn duration_words(d: Duration) -> String {
    let ms = d.as_millis();
    if ms < 1000 {
        format!("{ms} ms")
    } else if ms < 60_000 {
        format!("{:.1} s", ms as f64 / 1000.)
    } else {
        let s = ms / 1000;
        format!("{} min {} s", s / 60, s % 60)
    }
}

/// The statement (1-based) a file step ran, from its title ("Ran statement
/// 2 of retest.sql"); `None` for a step on the whole file.
pub fn statement_number(title: &str) -> Option<usize> {
    title.trim().strip_prefix("Ran statement ")?.split_whitespace().next()?.parse().ok()
}

/// Whether a statement changes data or the schema (a write), rather than
/// only reads: its verb, or a WITH that carries an INSERT, UPDATE or DELETE.
pub fn writes_data(sql: &str) -> bool {
    match verb(sql).as_str() {
        "INSERT" | "UPDATE" | "DELETE" | "MERGE" | "CREATE" | "ALTER" | "DROP" | "TRUNCATE" | "GRANT" | "REVOKE" | "CALL" | "EXEC" | "EXECUTE" => true,
        "WITH" => words(sql).iter().any(|w| matches!(w.trim_matches(|c: char| !c.is_alphanumeric()).to_uppercase().as_str(), "INSERT" | "UPDATE" | "DELETE")),
        _ => false,
    }
}

/// Whether a statement deletes rows or objects, for its red glyph.
pub(super) fn deleting(sql: &str) -> bool {
    matches!(verb(sql).as_str(), "DELETE" | "TRUNCATE" | "DROP")
}

/// COMMIT and ROLLBACK say their state; BEGIN does not.
pub(super) fn is_txn_control(statements: &[String]) -> bool {
    statements.iter().any(|s| matches!(verb(s).as_str(), "COMMIT" | "END" | "ROLLBACK"))
}
