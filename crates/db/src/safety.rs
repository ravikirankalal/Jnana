//! Per-connection safety: which statements write, which commit implicitly,
//! and the session setup that runs after every connect and reconnect
//! (read-only mode, statement timeout, engine settings, session SQL).

use super::{ConnectionProfile, Engine, sql};
use crate::sql::LexRules;

/// What a statement does, as far as its words tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatementClass {
    /// Only reads (SELECT, SHOW, EXPLAIN without ANALYZE of a write…).
    Read,
    /// Changes data (INSERT, UPDATE, DELETE, MERGE, CALL, PL/SQL blocks…).
    /// Unknown statements count as writes.
    Write,
    /// Changes the schema or privileges (CREATE, ALTER, DROP, TRUNCATE, GRANT…).
    Ddl,
    /// BEGIN, COMMIT, ROLLBACK, SAVEPOINT, SET TRANSACTION.
    Transaction,
    /// Session settings: SET, USE, RESET, ALTER SESSION.
    Session,
}

impl StatementClass {
    /// Whether a read-only connection refuses it.
    pub fn writes(self) -> bool {
        matches!(self, StatementClass::Write | StatementClass::Ddl)
    }
}

/// The kind an agent's `check` reports for a statement (phase 14h): a
/// [`StatementClass`] in the agents' words, where session settings are a
/// `command`. Serialized lower-case (`"read"`, `"ddl"`…). Unlike the
/// gutter's [`crate::StatementKind`], an unknown statement is a write.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckKind {
    Read,
    Write,
    Ddl,
    /// SET, USE, RESET, ALTER SESSION…
    Command,
    Transaction,
}

impl CheckKind {
    pub fn as_str(self) -> &'static str {
        match self {
            CheckKind::Read => "read",
            CheckKind::Write => "write",
            CheckKind::Ddl => "ddl",
            CheckKind::Command => "command",
            CheckKind::Transaction => "transaction",
        }
    }
}

impl From<StatementClass> for CheckKind {
    fn from(class: StatementClass) -> Self {
        match class {
            StatementClass::Read => CheckKind::Read,
            StatementClass::Write => CheckKind::Write,
            StatementClass::Ddl => CheckKind::Ddl,
            StatementClass::Transaction => CheckKind::Transaction,
            StatementClass::Session => CheckKind::Command,
        }
    }
}

/// The [`CheckKind`] of one statement, by [`classify`] (unknown
/// statements are writes).
pub fn check_kind(sql: &str, engine: Engine) -> CheckKind {
    classify(sql, engine).into()
}

/// One token of a statement, as the safety checks read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Lexeme {
    pub kind: sql::TokenKind,
    /// Upper-cased; a string literal without its quotes.
    pub text: String,
    /// It came from inside a MySQL executable comment (`/*! … */`).
    pub executable: bool,
}

/// The tokens of `stmt` without whitespace and comments, upper-cased, string
/// literals unquoted. On MySQL an executable comment (`/*! … */`,
/// `/*!50000 … */`, MariaDB's `/*M!100100 … */`) is read as its content,
/// since the server runs it.
pub(crate) fn lexemes(stmt: &str, engine: Engine) -> Vec<Lexeme> {
    lexemes_by(stmt, engine.dialect().lex_rules())
}

/// [`lexemes`] by lexical `rules`.
pub(crate) fn lexemes_by(stmt: &str, rules: &LexRules) -> Vec<Lexeme> {
    let mut out = Vec::new();
    lexemes_into(stmt, rules, false, &mut out);
    out
}

fn lexemes_into(stmt: &str, rules: &LexRules, executable: bool, out: &mut Vec<Lexeme>) {
    use sql::TokenKind;
    for t in sql::lex(stmt, rules) {
        let text = &stmt[t.start..t.end];
        match t.kind {
            TokenKind::Whitespace => {}
            TokenKind::Comment => {
                if rules.executable_comments
                    && let Some(inner) = executable_comment(text)
                {
                    lexemes_into(inner, rules, true, out);
                }
            }
            TokenKind::String => out.push(Lexeme { kind: t.kind, text: unquote_string(text).to_uppercase(), executable }),
            kind => out.push(Lexeme { kind, text: text.to_uppercase(), executable }),
        }
    }
}

/// The content of a MySQL executable comment, without its version number.
fn executable_comment(comment: &str) -> Option<&str> {
    let body = comment.strip_prefix("/*!").or_else(|| comment.strip_prefix("/*M!"))?;
    let body = body.strip_suffix("*/").unwrap_or(body);
    Some(body.trim_start_matches(|c: char| c.is_ascii_digit()))
}

fn unquote_string(text: &str) -> &str {
    let t = text.strip_prefix(['E', 'e', 'N', 'n']).filter(|r| r.starts_with('\'')).unwrap_or(text);
    let mut chars = t.chars();
    match (chars.next(), chars.next_back()) {
        (Some(open @ ('\'' | '"')), Some(close)) if open == close && t.len() >= 2 => &t[1..t.len() - 1],
        _ => t,
    }
}

pub(crate) fn words(stmt: &str, engine: Engine) -> Vec<String> {
    words_by(stmt, engine.dialect().lex_rules())
}

pub(crate) fn words_by(stmt: &str, rules: &LexRules) -> Vec<String> {
    use sql::TokenKind;
    lexemes_by(stmt, rules)
        .into_iter()
        .filter(|l| matches!(l.kind, TokenKind::Keyword | TokenKind::Ident | TokenKind::Function | TokenKind::Type))
        .map(|l| l.text)
        .collect()
}

/// Whether a MySQL executable comment in `stmt` holds words that change data
/// or the schema (`SELECT 1 /*! ; DELETE FROM t */`).
fn executable_comment_writes(stmt: &str, rules: &LexRules) -> bool {
    rules.executable_comments
        && lexemes_by(stmt, rules).iter().any(|l| {
            l.executable
                && matches!(
                    l.text.as_str(),
                    "INSERT" | "UPDATE" | "DELETE" | "MERGE" | "REPLACE" | "CALL" | "CREATE" | "ALTER" | "DROP" | "TRUNCATE"
                        | "RENAME" | "GRANT" | "REVOKE" | "LOAD" | "HANDLER" | "DO"
                )
        })
}

/// A statement that runs code on the server, whose returned rows are what it
/// read: `CALL`, and on MySQL / MariaDB a compound statement sent on its own
/// (`BEGIN NOT ATOMIC`, `IF`, `CASE`, a loop, a label).
pub(crate) fn runs_a_program(stmt: &str, engine: Engine) -> bool {
    let words = sql::leading_keywords(stmt, 3);
    let word = |i: usize| words.get(i).map(String::as_str).unwrap_or("");
    match word(0) {
        "CALL" => true,
        _ if engine != Engine::MySql => false,
        "BEGIN" => word(1) == "NOT" && word(2) == "ATOMIC",
        "IF" | "CASE" | "LOOP" | "WHILE" | "REPEAT" | "FOR" => true,
        _ => stmt.split_whitespace().next().is_some_and(|w| w.ends_with(':')),
    }
}

/// Data-changing words inside a WITH or EXPLAIN (not REPLACE: also a function).
const DML: [&str; 4] = ["INSERT", "UPDATE", "DELETE", "MERGE"];

/// Classifies one statement (see [`StatementClass`]).
///
/// Conservative: a statement whose words cannot be read, or that Jnana does
/// not know, is a [`StatementClass::Write`]; on MySQL an executable comment
/// (`/*!50000 DELETE FROM t */`) is classified by its content.
pub fn classify(stmt: &str, engine: Engine) -> StatementClass {
    engine.dialect().classify(stmt)
}

/// How a dialect reads a few statements differently (see [`classify_by`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ClassRules {
    /// `SELECT … INTO` creates a table or a file (not in PL/SQL).
    pub select_into_writes: bool,
    /// `BEGIN` / `DECLARE` open a PL/SQL block (a write), not a transaction.
    pub begin_is_block: bool,
}

/// [`classify`] by lexical and class rules (the dialects' shared core).
pub(crate) fn classify_by(stmt: &str, rules: &LexRules, class: ClassRules) -> StatementClass {
    let c = classify_words(stmt, rules, class);
    if matches!(c, StatementClass::Read | StatementClass::Session) && executable_comment_writes(stmt, rules) {
        return StatementClass::Write;
    }
    if !c.writes() && hides_a_write(stmt, rules, class) {
        return StatementClass::Write;
    }
    c
}

/// Words a statement that does more than read can start with.
const VERBS: &[&str] = &[
    "ALTER", "ANALYZE", "BEGIN", "CALL", "CHANGE", "CHECK", "COMMIT", "COPY", "CREATE", "DEALLOCATE", "DELETE", "DO", "DROP",
    "EXECUTE", "FLUSH", "GRANT", "HANDLER", "INSERT", "KILL", "LOAD", "LOCK", "MERGE", "OPTIMIZE", "PREPARE",
    "PURGE", "RELEASE", "RENAME", "REPAIR", "REPLACE", "RESET", "REVOKE", "ROLLBACK", "SAVEPOINT", "SELECT", "SET",
    "START", "STOP", "TRUNCATE", "UNLOCK", "UPDATE", "USE", "VACUUM", "WITH", "XA",
];

/// Whether the server may read in `stmt` (one statement as Jnana cut it) a
/// write that Jnana's own reading doesn't show: under one of the [`sql::readings`]
/// it is several statements, or its own words say more.
fn hides_a_write(stmt: &str, rules: &LexRules, class: ClassRules) -> bool {
    // Another statement takes a `;`; a read turned into a write, an INTO.
    if !stmt.contains(';') && !stmt.to_ascii_uppercase().contains("INTO") {
        return false;
    }
    sql::readings(stmt, rules, None).iter().any(|reading| {
        sql::split_ranges(stmt, reading).into_iter().enumerate().any(|(i, at)| {
            let piece = &stmt[at];
            // A syntax error for the server: it runs none of it.
            if !sql::finished(piece, reading) {
                return false;
            }
            let found = classify_words(piece, reading, class);
            if i == 0 {
                return found.writes();
            }
            // A further statement the server would run: anything but a read,
            // session settings and COMMIT included. Words that start no
            // statement are a syntax error there.
            found != StatementClass::Read
                && words_by(piece, reading).first().is_some_and(|w| VERBS.contains(&w.as_str()))
        })
    })
}

fn classify_words(stmt: &str, rules: &LexRules, class: ClassRules) -> StatementClass {
    let w = words_by(stmt, rules);
    let first = w.first().map(String::as_str).unwrap_or("");
    let second = w.get(1).map(String::as_str).unwrap_or("");
    let has_dml = || w.iter().skip(1).any(|x| DML.contains(&x.as_str()));
    match first {
        // Nothing readable: never taken as harmless.
        "" => StatementClass::Write,
        "SELECT" => {
            // SELECT … INTO creates a table (PostgreSQL) or a file (MySQL);
            // in PL/SQL it is not a top-level statement.
            if w.iter().any(|x| x == "INTO") && class.select_into_writes {
                StatementClass::Write
            } else {
                StatementClass::Read
            }
        }
        "WITH" => {
            if has_dml() || class.select_into_writes && w.iter().any(|x| x == "INTO") {
                StatementClass::Write
            } else {
                StatementClass::Read
            }
        }
        // MySQL: `TABLE t INTO OUTFILE`, and `VALUES` the same.
        "VALUES" | "TABLE" if class.select_into_writes && w.iter().any(|x| x == "INTO") => StatementClass::Write,
        "VALUES" | "TABLE" | "SHOW" | "PRAGMA" | "HELP" | "FETCH" => StatementClass::Read,
        // EXPLAIN ANALYZE (MySQL also DESCRIBE and DESC) runs the statement:
        // a read only when that is plainly one.
        "EXPLAIN" | "DESCRIBE" | "DESC" => {
            let analyze = w.iter().any(|x| x == "ANALYZE" || x == "ANALYSE");
            if analyze && !explains_a_read(&w) { StatementClass::Write } else { StatementClass::Read }
        }
        "BEGIN" | "DECLARE" if class.begin_is_block => StatementClass::Write,
        // MariaDB's `BEGIN NOT ATOMIC … END` is a block of statements, not a
        // transaction start.
        "BEGIN" if second == "NOT" && w.get(2).is_some_and(|x| x == "ATOMIC") => StatementClass::Write,
        "BEGIN" | "START" | "COMMIT" | "ROLLBACK" | "SAVEPOINT" | "RELEASE" | "END" | "ABORT" => StatementClass::Transaction,
        "SET" if second == "TRANSACTION" => StatementClass::Transaction,
        "SET" | "USE" | "RESET" | "DISCARD" | "LISTEN" | "UNLISTEN" => StatementClass::Session,
        "ALTER" if second == "SESSION" => StatementClass::Session,
        "CREATE" | "ALTER" | "DROP" | "TRUNCATE" | "RENAME" | "COMMENT" | "GRANT" | "REVOKE" | "REINDEX" | "CLUSTER"
        | "VACUUM" | "PURGE" | "FLASHBACK" | "AUDIT" | "NOAUDIT" | "OPTIMIZE" | "REPAIR" => StatementClass::Ddl,
        _ => StatementClass::Write,
    }
}

/// Whether what the EXPLAIN of words `w` plans is a `SELECT`, `VALUES`,
/// `TABLE` or `WITH` that changes nothing.
fn explains_a_read(w: &[String]) -> bool {
    const STARTS: [&str; 16] = [
        "SELECT", "VALUES", "TABLE", "WITH", "INSERT", "UPDATE", "DELETE", "MERGE", "UPSERT", "REPLACE", "EXECUTE",
        "CREATE", "DECLARE", "REFRESH", "CALL", "DO",
    ];
    let planned = w.iter().skip(1).find(|x| STARTS.contains(&x.as_str()));
    planned.is_some_and(|x| matches!(x.as_str(), "SELECT" | "VALUES" | "TABLE" | "WITH"))
        && !w.iter().any(|x| DML.contains(&x.as_str()) || x == "INTO")
}

/// Whether a read-only connection refuses `stmt`.
pub fn is_write(stmt: &str, engine: Engine) -> bool {
    classify(stmt, engine).writes()
}

/// Whether `stmt` commits an open transaction by itself: DDL on MySQL and
/// Oracle (PostgreSQL DDL is transactional), and MySQL `LOCK TABLES`.
pub fn implicit_commit(stmt: &str, engine: Engine) -> bool {
    engine.dialect().implicit_commit(stmt)
}

/// Whether any statement of `script` writes.
pub fn script_writes(script: &str, engine: Engine) -> bool {
    sql::split_statements(script, engine).iter().any(|s| is_write(s, engine))
}

/// The error a read-only connection gives instead of running a write.
pub fn read_only_message(connection: &str) -> String {
    format!("{connection} is read-only. This statement writes, so it was not run. Turn off Read-only in the connection’s Safety settings to change data here.")
}

pub(crate) fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// The verb of a PostgreSQL statement that cannot run inside a transaction
/// block (`VACUUM`, `CREATE INDEX CONCURRENTLY`, `CREATE DATABASE`, `ALTER
/// SYSTEM`, `DISCARD ALL`…), for the refusal on a confirm-commits
/// connection; `None` for any other statement or engine.
pub fn outside_transaction_verb(stmt: &str, engine: Engine) -> Option<String> {
    engine.dialect().outside_transaction_verb(stmt)
}

/// The table a `CREATE [LOCAL] TEMP|TEMPORARY TABLE` statement creates (as
/// written), to report it lost with the session. Oracle's global temporary
/// tables outlive the session, so they are not counted.
pub fn temp_table_name(stmt: &str) -> Option<String> {
    use sql::TokenKind;
    let lex = lexemes_by(stmt, &LexRules::STANDARD);
    let mut i = 0;
    let word = |i: usize| lex.get(i).map(|l| l.text.as_str()).unwrap_or("");
    if word(i) != "CREATE" {
        return None;
    }
    i += 1;
    if word(i) == "LOCAL" {
        i += 1;
    }
    if !matches!(word(i), "TEMP" | "TEMPORARY") || word(i + 1) != "TABLE" {
        return None;
    }
    i += 2;
    if word(i) == "IF" && word(i + 1) == "NOT" && word(i + 2) == "EXISTS" {
        i += 3;
    }
    let l = lex.get(i)?;
    if !matches!(l.kind, TokenKind::Ident | TokenKind::QuotedIdent | TokenKind::Function | TokenKind::Keyword) {
        return None;
    }
    // The name as written: find it again in the source to keep its case.
    let tokens = sql::lex(stmt, &LexRules::STANDARD);
    let mut seen = 0;
    for t in tokens {
        if matches!(t.kind, TokenKind::Whitespace | TokenKind::Comment) {
            continue;
        }
        if seen == i {
            return Some(stmt[t.start..t.end].to_string());
        }
        seen += 1;
    }
    None
}

/// Why `stmt` ties the query connection it ran on to the tab that ran it
/// (phase 5a pin rules): it leaves state that exists only on that
/// connection. `SET name` (not `SET TRANSACTION` or `SET LOCAL`, which end
/// with the transaction), MySQL user variables (`SET @name`), `USE db`,
/// Oracle `ALTER SESSION SET name`, temporary tables, `LOCK`, PostgreSQL
/// `LISTEN` and `PREPARE`. `RESET` and `DISCARD` pin nothing. The reason
/// is short, for "Pinned to pid N: SET search_path".
pub fn session_pin(stmt: &str) -> Option<String> {
    use sql::TokenKind;
    let tokens: Vec<(usize, &str)> = sql::lex(stmt, &LexRules::STANDARD)
        .into_iter()
        .filter(|t| !matches!(t.kind, TokenKind::Whitespace | TokenKind::Comment))
        .map(|t| (t.start, &stmt[t.start..t.end]))
        .collect();
    let word = |i: usize| tokens.get(i).map(|t| t.1).unwrap_or("");
    let upper = |i: usize| word(i).to_ascii_uppercase();
    // A name as written from token `i`: `search_path`, `@batch`,
    // `@@session.time_zone` (stops at `=`, `TO`, a space).
    let name = |i: usize| -> Option<String> {
        let (start, _) = tokens.get(i)?;
        let n: String = stmt[*start..].chars().take_while(|c| c.is_alphanumeric() || "_$#@.".contains(*c)).collect();
        (!n.is_empty()).then_some(n)
    };
    match upper(0).as_str() {
        "SET" => {
            let i = match upper(1).as_str() {
                // MariaDB's `SET STATEMENT … FOR` lasts one statement.
                "TRANSACTION" | "LOCAL" | "STATEMENT" | "" => return None,
                "SESSION" if upper(2) == "CHARACTERISTICS" => return Some("SET SESSION CHARACTERISTICS".into()),
                "SESSION" if upper(2) == "TRANSACTION" => return None,
                // MySQL `SET GLOBAL`: the server's, not this session's.
                "GLOBAL" | "PERSIST" | "PERSIST_ONLY" => return None,
                "SESSION" => 2,
                _ => 1,
            };
            let n = name(i)?;
            if let Some(var) = n.strip_prefix("@@") {
                let lower = var.to_ascii_lowercase();
                if lower.starts_with("global.") || lower.starts_with("persist") {
                    return None;
                }
                let var = if lower.starts_with("session.") { &var["session.".len()..] } else { var };
                return Some(format!("SET {var}"));
            }
            Some(format!("SET {n}"))
        }
        "USE" => Some(format!("USE {}", name(1)?)),
        "ALTER" if upper(1) == "SESSION" => match upper(2).as_str() {
            "SET" => Some(format!("ALTER SESSION SET {}", name(3)?)),
            _ => Some("ALTER SESSION".into()),
        },
        "LOCK" => Some(match upper(1).as_str() {
            "TABLES" => "LOCK TABLES".into(),
            _ => "LOCK TABLE".into(),
        }),
        "LISTEN" => Some(format!("LISTEN {}", name(1)?)),
        "PREPARE" => Some(format!("PREPARE {}", name(1)?)),
        "CREATE" => {
            let shown = |t: String| Some(format!("temporary table {t}"));
            if let Some(t) = temp_table_name(stmt) {
                return shown(t);
            }
            // Oracle 18c private temporary tables live with the session.
            (upper(1) == "PRIVATE" && upper(2) == "TEMPORARY" && upper(3) == "TABLE").then(|| word(4).to_string()).and_then(shown)
        }
        _ => None,
    }
}

/// The safety statements of `p`, run last in the setup (after the
/// profile's session SQL, so it cannot undo them): server read-only mode,
/// and autocommit off for MySQL confirm-commits connections.
pub fn safety_statements(p: &ConnectionProfile) -> Vec<String> {
    p.engine.dialect().safety_statements(p)
}

/// The session setup run after every connect and reconnect, in order:
/// statement timeout, engine settings, the profile's session SQL, then the
/// safety statements last ([`safety_statements`]). `mariadb` picks
/// MariaDB's timeout variable over MySQL's.
pub fn setup_statements(p: &ConnectionProfile, mariadb: bool) -> Vec<String> {
    let mut out = p.engine.dialect().setup_statements(p, mariadb);
    out.extend(session_sql(p));
    out.extend(safety_statements(p));
    out
}

/// The profile's own session SQL, split into statements.
pub fn session_sql(p: &ConnectionProfile) -> Vec<String> {
    sql::split_statements(&p.session_sql, p.engine)
}

/// A check that the server holds a safety setting, run after the setup (on
/// connect and every reconnect) and after user statements that change
/// session or transaction settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SafetyCheck {
    /// A one-row, one-column read.
    pub sql: &'static str,
    /// The value it must read (compared case-insensitively).
    pub expect: &'static str,
    /// The statement that turns the setting back on.
    pub restore: &'static str,
    /// The connect failure's detail when the setup could not set it.
    pub detail: &'static str,
}

/// Read-only mode could not be turned on (a connect failure's detail).
pub const READ_ONLY_NOT_SET: &str = "Read-only mode couldn’t be turned on.";
/// The session SQL left a read-write transaction open on a read-only
/// PostgreSQL profile (a connect failure's detail).
pub const READ_ONLY_TXN_OPEN: &str =
    "The connection’s session SQL left a transaction open that isn’t read-only. Remove BEGIN (or end the transaction) in the session SQL.";
/// Autocommit could not be turned off (a connect failure's detail).
pub const AUTOCOMMIT_NOT_OFF: &str = "Autocommit couldn’t be turned off.";

/// The checks for `p`'s safety settings (see [`safety_statements`]).
/// `version` is the server's (`ServerInfo::version`): MariaDB before 11.1
/// names the read-only variable `tx_read_only`.
pub fn safety_checks(p: &ConnectionProfile, version: &str) -> Vec<SafetyCheck> {
    p.engine.dialect().safety_checks(p, version)
}

/// Whether `version` (`MariaDB 10.11.6-MariaDB-…`) is a MariaDB older than 11.1.
pub(crate) fn mariadb_before_11_1(version: &str) -> bool {
    let Some(rest) = version.strip_prefix("MariaDB ") else { return false };
    let mut parts = rest.split(|c: char| !c.is_ascii_digit()).filter(|p| !p.is_empty());
    let major: u32 = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    let minor: u32 = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    (major, minor) < (11, 1)
}

/// The message on a statement that turned the server's read-only mode (or,
/// on a confirm-commits MySQL connection, autocommit) off, after Jnana
/// turned it back on (decision D7).
/// What a failed drift restore says: the statement ran, the setting it
/// turned off could not be turned back on (or checked), and the session
/// takes no more statements until it is replaced.
pub fn restore_failed_message(check: &SafetyCheck, error: &str) -> String {
    let what = if check.detail == AUTOCOMMIT_NOT_OFF { "turned autocommit on" } else { "turned the server’s read-only mode off" };
    format!(
        "This statement ran and {what}, and Jnana couldn’t turn it back ({error}). No more statements run on this session; reconnect to continue."
    )
}

/// What a failed safety re-check says: the statement ran, but the server's
/// safety settings could not be read back afterwards.
pub fn recheck_failed_message(error: &str) -> String {
    format!(
        "This statement ran, but Jnana couldn’t check the server’s safety settings afterwards ({error}). No more statements run on this session; reconnect to continue."
    )
}

pub fn drift_message(check: &SafetyCheck) -> &'static str {
    if check.detail == AUTOCOMMIT_NOT_OFF {
        "The server’s autocommit was turned on by this statement and has been turned back off."
    } else {
        "The server’s read-only mode was turned off by this statement and has been turned back on."
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn statement_kinds_for_check() {
        use super::{CheckKind, Engine, check_kind};
        let cases: [(&str, Engine, CheckKind); 14] = [
            ("SELECT * FROM orders", Engine::Postgres, CheckKind::Read),
            ("SHOW TABLES", Engine::MySql, CheckKind::Read),
            ("UPDATE orders SET status = 'x'", Engine::Postgres, CheckKind::Write),
            ("CALL refresh()", Engine::MySql, CheckKind::Write),
            ("BEGIN UPDATE t SET a = 1; END;", Engine::Oracle, CheckKind::Write),
            ("frobnicate", Engine::Postgres, CheckKind::Write),
            ("CREATE TABLE t (id int)", Engine::MySql, CheckKind::Ddl),
            ("TRUNCATE TABLE t", Engine::Oracle, CheckKind::Ddl),
            ("SET search_path TO nfs", Engine::Postgres, CheckKind::Command),
            ("USE shop", Engine::MySql, CheckKind::Command),
            ("ALTER SESSION SET CURRENT_SCHEMA = NFS", Engine::Oracle, CheckKind::Command),
            ("BEGIN", Engine::Postgres, CheckKind::Transaction),
            ("ROLLBACK TO SAVEPOINT a", Engine::MySql, CheckKind::Transaction),
            ("COMMIT", Engine::Oracle, CheckKind::Transaction),
        ];
        for (sql, engine, kind) in cases {
            assert_eq!(check_kind(sql, engine), kind, "{sql} on {engine:?}");
        }
        assert_eq!(serde_json::to_string(&CheckKind::Ddl).unwrap(), "\"ddl\"");
        assert_eq!(CheckKind::Command.as_str(), "command");
    }

    #[test]
    fn session_pin_reasons() {
        assert_eq!(session_pin("SET search_path TO nfs, public").as_deref(), Some("SET search_path"));
        assert_eq!(session_pin("set search_path = nfs").as_deref(), Some("SET search_path"));
        assert_eq!(session_pin("SET SESSION sql_mode = 'ANSI'").as_deref(), Some("SET sql_mode"));
        assert_eq!(session_pin("SET @batch = 42").as_deref(), Some("SET @batch"));
        assert_eq!(session_pin("SET @@session.time_zone = '+00:00'").as_deref(), Some("SET time_zone"));
        assert_eq!(session_pin("SET ROLE recon_analyst").as_deref(), Some("SET ROLE"));
        assert_eq!(session_pin("USE shop").as_deref(), Some("USE shop"));
        assert_eq!(session_pin("ALTER SESSION SET NLS_DATE_FORMAT = 'YYYY-MM-DD'").as_deref(), Some("ALTER SESSION SET NLS_DATE_FORMAT"));
        assert_eq!(session_pin("ALTER SESSION SET CURRENT_SCHEMA = NFS_OPS").as_deref(), Some("ALTER SESSION SET CURRENT_SCHEMA"));
        assert_eq!(session_pin("CREATE TEMP TABLE tmp_late AS SELECT 1").as_deref(), Some("temporary table tmp_late"));
        assert_eq!(session_pin("CREATE TEMPORARY TABLE t (id int)").as_deref(), Some("temporary table t"));
        assert_eq!(session_pin("CREATE PRIVATE TEMPORARY TABLE ora$ptt_x (id number)").as_deref(), Some("temporary table ora$ptt_x"));
        assert_eq!(session_pin("LOCK TABLES orders WRITE").as_deref(), Some("LOCK TABLES"));
        assert_eq!(session_pin("LOCK TABLE orders IN EXCLUSIVE MODE").as_deref(), Some("LOCK TABLE"));
        assert_eq!(session_pin("LISTEN orders_changed").as_deref(), Some("LISTEN orders_changed"));
        assert_eq!(session_pin("-- set it\nSET search_path TO x").as_deref(), Some("SET search_path"));
    }

    #[test]
    fn statements_that_pin_nothing() {
        for stmt in [
            "SELECT 1",
            "SET TRANSACTION ISOLATION LEVEL SERIALIZABLE",
            "SET LOCAL search_path TO x",
            "SET GLOBAL max_connections = 10",
            "SET SESSION TRANSACTION READ ONLY",
            "SET @@global.time_zone = '+00:00'",
            "RESET search_path",
            "DISCARD ALL",
            "CREATE TABLE t (id int)",
            "CREATE GLOBAL TEMPORARY TABLE g (id number)",
            "UPDATE t SET a = 1",
            "",
        ] {
            assert_eq!(session_pin(stmt), None, "{stmt}");
        }
    }
    use std::time::Duration;

    use super::*;
    use StatementClass::*;

    #[test]
    fn classifies() {
        let pg = |s| classify(s, Engine::Postgres);
        assert_eq!(pg("select 1"), Read);
        assert_eq!(pg("-- hi\n SELECT * FROM t WHERE x = 'DELETE'"), Read);
        assert_eq!(pg("with x as (select 1) select * from x"), Read);
        assert_eq!(pg("WITH d AS (DELETE FROM t RETURNING *) SELECT * FROM d"), Write);
        assert_eq!(pg("SELECT * INTO new_t FROM t"), Write);
        assert_eq!(pg("explain select 1"), Read);
        assert_eq!(pg("EXPLAIN ANALYZE DELETE FROM t"), Write);
        assert_eq!(pg("update t set a = 1"), Write);
        assert_eq!(pg("CALL p()"), Write);
        assert_eq!(pg("create table t (a int)"), Ddl);
        assert_eq!(pg("BEGIN"), Transaction);
        assert_eq!(pg("SET search_path TO x"), Session);
        assert_eq!(pg("SET TRANSACTION READ ONLY"), Transaction);
        assert_eq!(pg("frobnicate"), Write, "unknown counts as a write");
        assert_eq!(classify("BEGIN NULL; END;", Engine::Oracle), Write);
        assert_eq!(classify("ALTER SESSION SET NLS_DATE_FORMAT = 'YYYY'", Engine::Oracle), Session);
        assert_eq!(classify("SHOW TABLES", Engine::MySql), Read);
        assert_eq!(classify("USE shop", Engine::MySql), Session);
        assert!(is_write("REPLACE INTO t VALUES (1)", Engine::MySql));
        assert!(!is_write("DESC t", Engine::MySql));
    }

    #[test]
    fn implicit_commits_by_engine() {
        assert!(!implicit_commit("CREATE TABLE t (a int)", Engine::Postgres));
        assert!(implicit_commit("create table t (a int)", Engine::MySql));
        assert!(implicit_commit("TRUNCATE TABLE t", Engine::Oracle));
        assert!(implicit_commit("LOCK TABLES t WRITE", Engine::MySql));
        assert!(!implicit_commit("INSERT INTO t VALUES (1)", Engine::MySql));
        for sql in ["CLONE LOCAL DATA DIRECTORY = '/tmp/c'", "IMPORT TABLE FROM '/tmp/t.sdi'", "SET DEFAULT ROLE r TO u", "BACKUP STAGE START"] {
            assert!(implicit_commit(sql, Engine::MySql), "{sql}");
        }
        let script = "INSERT INTO t VALUES (1);\nALTER TABLE t ADD c INT;\nDELETE FROM t;";
        assert!(script_writes(script, Engine::MySql));
        assert!(!script_writes("SELECT 1; SHOW TABLES", Engine::MySql));
    }

    #[test]
    fn opens_in_per_engine() {
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.opens_in = Some("sales".into());
        // With the server's path: only the server knows it.
        assert_eq!(
            setup_statements(&p, false),
            ["SELECT set_config('search_path', 'sales' || ', ' || current_setting('search_path'), false)"]
        );
        // With a configured path: Opens in first, not twice.
        p.engine_settings.postgres.search_path = "app, sales, public".into();
        assert_eq!(setup_statements(&p, false), ["SET search_path TO sales, app, public"]);
        p.opens_in = Some("It's".into());
        p.engine_settings.postgres.search_path.clear();
        assert!(setup_statements(&p, false)[0].contains("'\"It''s\"' ||"), "{:?}", setup_statements(&p, false));
        p.opens_in = Some("  ".into());
        assert!(setup_statements(&p, false).is_empty(), "blank is none");

        let mut o = ConnectionProfile::new(Engine::Oracle);
        o.opens_in = Some("sales".into());
        assert_eq!(setup_statements(&o, false), ["ALTER SESSION SET CURRENT_SCHEMA = SALES"]);
        o.opens_in = Some("MixedCase".into());
        assert_eq!(setup_statements(&o, false), ["ALTER SESSION SET CURRENT_SCHEMA = \"MixedCase\""]);

        let mut m = ConnectionProfile::new(Engine::MySql);
        m.opens_in = Some("sales".into());
        assert_eq!(setup_statements(&m, false), ["SET SESSION autocommit = 0"], "MySQL: the database is the schema");
        assert_eq!(m.opens_in(), None);
    }

    #[test]
    fn setup_per_engine() {
        let mut p = ConnectionProfile::new(Engine::Postgres);
        assert!(setup_statements(&p, false).is_empty());
        p.read_only = true;
        p.statement_timeout = Some(Duration::from_secs(30));
        p.engine_settings.postgres.search_path = "app, public".into();
        p.session_sql = "SET ROLE reporting;\nSET work_mem = '64MB';".into();
        // The safety statement comes last, after the session SQL.
        assert_eq!(setup_statements(&p, false), [
            "SET statement_timeout = 30000",
            "SET search_path TO app, public",
            "SET ROLE reporting",
            "SET work_mem = '64MB'",
            "SET SESSION CHARACTERISTICS AS TRANSACTION READ ONLY",
        ]);
        assert_eq!(safety_checks(&p, "PostgreSQL 16.2")[0].sql, "SHOW default_transaction_read_only");
        // A transaction the session SQL left open must be read-only too.
        assert_eq!(safety_checks(&p, "PostgreSQL 16.2")[1].sql, "SHOW transaction_read_only");
        assert_eq!(safety_checks(&p, "PostgreSQL 16.2")[1].detail, READ_ONLY_TXN_OPEN);
        let mut m = ConnectionProfile::new(Engine::MySql);
        m.read_only = true;
        m.statement_timeout = Some(Duration::from_millis(1500));
        m.engine_settings.mysql.sql_mode = "STRICT_ALL_TABLES,ANSI_QUOTES".into();
        assert_eq!(setup_statements(&m, true), [
            "SET SESSION max_statement_time = 1.500",
            "SET SESSION sql_mode = 'STRICT_ALL_TABLES,ANSI_QUOTES'",
            "SET SESSION TRANSACTION READ ONLY",
            "SET SESSION autocommit = 0",
        ]);
        assert_eq!(setup_statements(&m, false)[0], "SET SESSION max_execution_time = 1500");
        let mut o = ConnectionProfile::new(Engine::Oracle);
        o.read_only = true;
        o.engine_settings.oracle.nls = vec![
            ("nls_date_format".into(), "YYYY-MM-DD HH24:MI:SS".into()),
            ("bad name; drop".into(), "x".into()),
        ];
        assert_eq!(setup_statements(&o, false), ["ALTER SESSION SET NLS_DATE_FORMAT = 'YYYY-MM-DD HH24:MI:SS'"]);
        assert!(safety_checks(&o, "Oracle 23").is_empty());
        assert!(read_only_message("nfs-prod").starts_with("nfs-prod is read-only."));
    }

    #[test]
    fn mysql_typed_autocommit_settings() {
        use crate::engine::mysql::dialect::autocommit_set;
        for off in [
            "set autocommit = 0",
            "SET SESSION autocommit=OFF",
            "SET LOCAL autocommit = false",
            "SET @@autocommit = 0",
            "SET @@session.autocommit = 'OFF'",
            "SET @@local.autocommit := 0",
            "SET sql_safe_updates = 1, autocommit = 0",
            "SET autocommit = 1, @@session.autocommit = 0",
        ] {
            assert_eq!(autocommit_set(off), Some(Some(false)), "{off}");
        }
        for on in ["SET autocommit = 1", "set session autocommit = ON", "SET @@autocommit = TRUE", "SET names utf8mb4, autocommit = 1"] {
            assert_eq!(autocommit_set(on), Some(Some(true)), "{on}");
        }
        // Only the server knows these values.
        assert_eq!(autocommit_set("SET autocommit = DEFAULT"), Some(None));
        assert_eq!(autocommit_set("SET autocommit = @saved"), Some(None));
        // Not the session's autocommit.
        for none in [
            "SET GLOBAL autocommit = 0",
            "SET @@global.autocommit = 0",
            "SET GLOBAL sql_mode = '', autocommit = 0",
            "SET @autocommit = 0",
            "SET SESSION sql_safe_updates = 1",
            "SELECT @@autocommit",
            "SET TRANSACTION READ ONLY",
        ] {
            assert_eq!(autocommit_set(none), None, "{none}");
        }
        // On a confirm-commits connection the gate refuses a literal one
        // (`gate::switches_autocommit_on`); the safety re-check restores
        // the others (`DEFAULT`, a variable).
        assert!(crate::gate::switches_autocommit_on("SET autocommit = 1", Engine::MySql));
    }

    #[test]
    fn mysql_confirm_commits_turns_autocommit_off_last() {
        let mut m = ConnectionProfile::new(Engine::MySql);
        m.confirm_commits = true;
        m.session_sql = "SET SESSION sql_safe_updates = 1".into();
        assert_eq!(setup_statements(&m, false), ["SET SESSION sql_safe_updates = 1", "SET SESSION autocommit = 0"]);
        let checks = safety_checks(&m, "MySQL 8.4.0");
        assert_eq!(checks.len(), 1);
        assert_eq!((checks[0].sql, checks[0].expect), ("SELECT @@session.autocommit", "0"));
        assert_eq!(checks[0].detail, AUTOCOMMIT_NOT_OFF);
        // Production confirms commits too; read-only adds its own check.
        let mut p = ConnectionProfile::new(Engine::MySql);
        p.environment = Some(crate::Environment::Production);
        p.read_only = true;
        assert_eq!(safety_statements(&p), ["SET SESSION TRANSACTION READ ONLY", "SET SESSION autocommit = 0"]);
        assert_eq!(safety_checks(&p, "MySQL 8.0.36")[0].sql, "SELECT @@session.transaction_read_only");
        assert_eq!(safety_checks(&p, "MariaDB 10.11.6-MariaDB")[0].sql, "SELECT @@session.tx_read_only");
        assert_eq!(safety_checks(&p, "MariaDB 11.4.2-MariaDB")[0].sql, "SELECT @@session.transaction_read_only");
        // Every MySQL connection, the default one too.
        assert_eq!(safety_statements(&ConnectionProfile::new(Engine::MySql)), ["SET SESSION autocommit = 0"]);
        assert!(drift_message(&safety_checks(&p, "MySQL 8.0.36")[0]).contains("read-only mode was turned off"));
    }

    #[test]
    fn classifier_fixes() {
        let my = |s| classify(s, Engine::MySql);
        // MySQL executable comments run: classified by their content.
        assert_eq!(my("/*!50000 DELETE FROM t */"), Write);
        assert_eq!(my("/*! DROP TABLE t */"), Ddl);
        assert_eq!(my("/*M!100100 UPDATE t SET a = 1 */"), Write);
        assert_eq!(my("SELECT 1 /*!50000 , (SELECT 1) */"), Read);
        assert_eq!(my("SELECT 1 /*! ; DELETE FROM t */"), Write);
        assert_eq!(my("SET @x = 1 /*! , @y = (DELETE) */"), Write);
        // A plain comment is still a comment.
        assert_eq!(my("/* DELETE */ SELECT 1"), Read);
        assert_eq!(classify("/*!50000 DELETE FROM t */", Engine::Postgres), Write, "unreadable is a write");
        // Words that cannot be read are never harmless.
        assert_eq!(classify("'DELETE FROM t'", Engine::Postgres), Write);
        assert_eq!(classify("42", Engine::Postgres), Write);
        // Oracle CALL and PL/SQL blocks write.
        let ora = |s| classify(s, Engine::Oracle);
        assert_eq!(ora("CALL p()"), Write);
        assert_eq!(ora("BEGIN UPDATE t SET a = 1; END;"), Write);
        assert_eq!(ora("DECLARE n NUMBER; BEGIN n := 1; END;"), Write);
        assert_eq!(classify("CALL p()", Engine::Postgres), Write);
        assert_eq!(classify("CALL p()", Engine::MySql), Write);
    }

    #[test]
    fn statements_outside_a_transaction() {
        let v = |s| outside_transaction_verb(s, Engine::Postgres);
        assert_eq!(v("VACUUM ANALYZE t").as_deref(), Some("VACUUM"));
        assert_eq!(v("create index concurrently i on t (a)").as_deref(), Some("CREATE INDEX CONCURRENTLY"));
        assert_eq!(v("CREATE UNIQUE INDEX CONCURRENTLY i ON t (a)").as_deref(), Some("CREATE INDEX CONCURRENTLY"));
        assert_eq!(v("DROP INDEX CONCURRENTLY i").as_deref(), Some("DROP INDEX CONCURRENTLY"));
        assert_eq!(v("CREATE DATABASE x").as_deref(), Some("CREATE DATABASE"));
        assert_eq!(v("ALTER SYSTEM SET work_mem = '1MB'").as_deref(), Some("ALTER SYSTEM"));
        assert_eq!(v("DISCARD ALL").as_deref(), Some("DISCARD ALL"));
        assert_eq!(v("CREATE INDEX i ON t (a)"), None);
        assert_eq!(v("DISCARD TEMP"), None);
        assert_eq!(outside_transaction_verb("VACUUM", Engine::MySql), None);
    }

    #[test]
    fn temporary_tables() {
        assert_eq!(temp_table_name("CREATE TEMP TABLE scratch (a int)").as_deref(), Some("scratch"));
        assert_eq!(temp_table_name("create temporary table if not exists Work AS SELECT 1").as_deref(), Some("Work"));
        assert_eq!(temp_table_name("CREATE LOCAL TEMPORARY TABLE \"T\" (a int)").as_deref(), Some("\"T\""));
        assert_eq!(temp_table_name("CREATE TABLE t (a int)"), None);
        assert_eq!(temp_table_name("CREATE GLOBAL TEMPORARY TABLE g (a int)"), None);
    }
}
