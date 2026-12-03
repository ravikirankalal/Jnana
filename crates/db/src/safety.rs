//! Per-connection safety: which statements write, which commit implicitly,
//! and the session setup that runs after every connect and reconnect
//! (read-only mode, statement timeout, engine settings, session SQL).

use super::{ConnectionProfile, Engine, sql};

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
    let mut out = Vec::new();
    lexemes_into(stmt, engine, false, &mut out);
    out
}

fn lexemes_into(stmt: &str, engine: Engine, executable: bool, out: &mut Vec<Lexeme>) {
    use sql::{TokenKind, tokenize};
    for t in tokenize(stmt, engine) {
        let text = &stmt[t.start..t.end];
        match t.kind {
            TokenKind::Whitespace => {}
            TokenKind::Comment => {
                if engine == Engine::MySql
                    && let Some(inner) = executable_comment(text)
                {
                    lexemes_into(inner, engine, true, out);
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

fn words(stmt: &str, engine: Engine) -> Vec<String> {
    use sql::TokenKind;
    lexemes(stmt, engine)
        .into_iter()
        .filter(|l| matches!(l.kind, TokenKind::Keyword | TokenKind::Ident | TokenKind::Function | TokenKind::Type))
        .map(|l| l.text)
        .collect()
}

/// Whether a MySQL executable comment in `stmt` holds words that change data
/// or the schema (`SELECT 1 /*! ; DELETE FROM t */`).
fn executable_comment_writes(stmt: &str, engine: Engine) -> bool {
    engine == Engine::MySql
        && lexemes(stmt, engine).iter().any(|l| {
            l.executable
                && matches!(
                    l.text.as_str(),
                    "INSERT" | "UPDATE" | "DELETE" | "MERGE" | "REPLACE" | "CALL" | "CREATE" | "ALTER" | "DROP" | "TRUNCATE"
                        | "RENAME" | "GRANT" | "REVOKE" | "LOAD" | "HANDLER" | "DO"
                )
        })
}

/// Data-changing words inside a WITH or EXPLAIN (not REPLACE: also a function).
const DML: [&str; 4] = ["INSERT", "UPDATE", "DELETE", "MERGE"];

/// Classifies one statement (see [`StatementClass`]).
///
/// Conservative: a statement whose words cannot be read, or that Jnana does
/// not know, is a [`StatementClass::Write`]; on MySQL an executable comment
/// (`/*!50000 DELETE FROM t */`) is classified by its content.
pub fn classify(stmt: &str, engine: Engine) -> StatementClass {
    let class = classify_words(stmt, engine);
    if matches!(class, StatementClass::Read | StatementClass::Session) && executable_comment_writes(stmt, engine) {
        return StatementClass::Write;
    }
    class
}

fn classify_words(stmt: &str, engine: Engine) -> StatementClass {
    let w = words(stmt, engine);
    let first = w.first().map(String::as_str).unwrap_or("");
    let second = w.get(1).map(String::as_str).unwrap_or("");
    let has_dml = || w.iter().skip(1).any(|x| DML.contains(&x.as_str()));
    match first {
        // Nothing readable: never taken as harmless.
        "" => StatementClass::Write,
        "SELECT" => {
            // SELECT … INTO creates a table (PostgreSQL) or a file (MySQL);
            // in PL/SQL it is not a top-level statement.
            if w.iter().any(|x| x == "INTO") && engine != Engine::Oracle {
                StatementClass::Write
            } else {
                StatementClass::Read
            }
        }
        "WITH" => {
            if has_dml() { StatementClass::Write } else { StatementClass::Read }
        }
        "VALUES" | "TABLE" | "SHOW" | "DESCRIBE" | "DESC" | "PRAGMA" | "HELP" | "FETCH" => StatementClass::Read,
        "EXPLAIN" => {
            let analyze = w.iter().any(|x| x == "ANALYZE");
            if analyze && (has_dml() || w.iter().any(|x| x == "CREATE")) { StatementClass::Write } else { StatementClass::Read }
        }
        "BEGIN" | "DECLARE" if engine == Engine::Oracle => StatementClass::Write,
        "BEGIN" | "START" | "COMMIT" | "ROLLBACK" | "SAVEPOINT" | "RELEASE" | "END" | "ABORT" => StatementClass::Transaction,
        "SET" if second == "TRANSACTION" => StatementClass::Transaction,
        "SET" | "USE" | "RESET" | "DISCARD" | "LISTEN" | "UNLISTEN" => StatementClass::Session,
        "ALTER" if second == "SESSION" => StatementClass::Session,
        "CREATE" | "ALTER" | "DROP" | "TRUNCATE" | "RENAME" | "COMMENT" | "GRANT" | "REVOKE" | "REINDEX" | "CLUSTER"
        | "VACUUM" | "PURGE" | "FLASHBACK" | "AUDIT" | "NOAUDIT" | "OPTIMIZE" | "REPAIR" => StatementClass::Ddl,
        _ => StatementClass::Write,
    }
}

/// Whether a read-only connection refuses `stmt`.
pub fn is_write(stmt: &str, engine: Engine) -> bool {
    classify(stmt, engine).writes()
}

/// Whether `stmt` commits an open transaction by itself: DDL on MySQL and
/// Oracle (PostgreSQL DDL is transactional), and MySQL `LOCK TABLES`.
pub fn implicit_commit(stmt: &str, engine: Engine) -> bool {
    match engine {
        Engine::Postgres => false,
        Engine::MySql => {
            classify(stmt, engine) == StatementClass::Ddl || {
                let w = words(stmt, engine);
                matches!(w.first().map(String::as_str), Some("LOCK" | "UNLOCK")) && w.get(1).is_some_and(|x| x == "TABLES")
            }
        }
        Engine::Oracle => classify(stmt, engine) == StatementClass::Ddl,
    }
}

/// The statements of `script` that would commit implicitly, to confirm
/// before the run (the ImplicitCommit dialog).
#[allow(dead_code)]
pub(crate) fn implicit_commits(script: &str, engine: Engine) -> Vec<String> {
    sql::split_statements(script, engine).into_iter().filter(|s| implicit_commit(s, engine)).collect()
}

/// Whether any statement of `script` writes.
pub fn script_writes(script: &str, engine: Engine) -> bool {
    sql::split_statements(script, engine).iter().any(|s| is_write(s, engine))
}

/// The error a read-only connection gives instead of running a write.
pub fn read_only_message(connection: &str) -> String {
    format!("{connection} is read-only. This statement writes, so it was not run. Turn off Read-only in the connection’s Safety settings to change data here.")
}

fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// The verb of a PostgreSQL statement that cannot run inside a transaction
/// block (`VACUUM`, `CREATE INDEX CONCURRENTLY`, `CREATE DATABASE`, `ALTER
/// SYSTEM`, `DISCARD ALL`…), for the refusal on a confirm-commits
/// connection; `None` for any other statement or engine.
pub fn outside_transaction_verb(stmt: &str, engine: Engine) -> Option<String> {
    if engine != Engine::Postgres {
        return None;
    }
    let w = words(stmt, engine);
    let at = |i: usize| w.get(i).map(String::as_str).unwrap_or("");
    let concurrently = w.iter().any(|x| x == "CONCURRENTLY");
    let verb = match (at(0), at(1)) {
        ("VACUUM", _) => "VACUUM".to_string(),
        ("CREATE" | "DROP", "DATABASE" | "TABLESPACE") => format!("{} {}", at(0), at(1)),
        ("CREATE", "UNIQUE") if at(2) == "INDEX" && concurrently => "CREATE INDEX CONCURRENTLY".into(),
        ("CREATE" | "DROP", "INDEX") if concurrently => format!("{} INDEX CONCURRENTLY", at(0)),
        ("REINDEX", "DATABASE" | "SYSTEM") => format!("REINDEX {}", at(1)),
        ("REINDEX", _) if concurrently => "REINDEX CONCURRENTLY".into(),
        ("ALTER", "SYSTEM") => "ALTER SYSTEM".into(),
        ("DISCARD", "ALL") => "DISCARD ALL".into(),
        ("CLUSTER", "") => "CLUSTER".into(),
        ("ALTER", "TYPE") if w.windows(2).any(|p| p[0] == "ADD" && p[1] == "VALUE") => "ALTER TYPE … ADD VALUE".into(),
        _ => return None,
    };
    Some(verb)
}

/// The table a `CREATE [LOCAL] TEMP|TEMPORARY TABLE` statement creates (as
/// written), to report it lost with the session. Oracle's global temporary
/// tables outlive the session, so they are not counted.
pub fn temp_table_name(stmt: &str) -> Option<String> {
    use sql::TokenKind;
    let lex = lexemes(stmt, Engine::Postgres);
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
    let tokens = sql::tokenize(stmt, Engine::Postgres);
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

/// The safety statements of `p`, run last in the setup (after the
/// profile's session SQL, so it cannot undo them): server read-only mode,
/// and autocommit off for MySQL confirm-commits connections.
pub fn safety_statements(p: &ConnectionProfile) -> Vec<String> {
    let mut out = Vec::new();
    match p.engine {
        Engine::Postgres if p.read_only => out.push("SET SESSION CHARACTERISTICS AS TRANSACTION READ ONLY".into()),
        Engine::MySql => {
            if p.read_only {
                out.push("SET SESSION TRANSACTION READ ONLY".into());
            }
            if p.confirms_commits() {
                out.push("SET SESSION autocommit = 0".into());
            }
        }
        // No session-wide read-only mode: the statement check only.
        _ => {}
    }
    out
}

/// The session setup run after every connect and reconnect, in order:
/// statement timeout, engine settings, the profile's session SQL, then the
/// safety statements last ([`safety_statements`]). `mariadb` picks
/// MariaDB's timeout variable over MySQL's.
pub fn setup_statements(p: &ConnectionProfile, mariadb: bool) -> Vec<String> {
    let mut out = Vec::new();
    match p.engine {
        Engine::Postgres => {
            if let Some(t) = p.statement_timeout {
                out.push(format!("SET statement_timeout = {}", t.as_millis().max(1)));
            }
            let path = p.engine_settings.postgres.search_path.trim();
            if !path.is_empty() {
                out.push(format!("SET search_path TO {path}"));
            }
        }
        Engine::MySql => {
            if let Some(t) = p.statement_timeout {
                if mariadb {
                    out.push(format!("SET SESSION max_statement_time = {:.3}", t.as_secs_f64().max(0.001)));
                } else {
                    out.push(format!("SET SESSION max_execution_time = {}", t.as_millis().max(1)));
                }
            }
            let mode = p.engine_settings.mysql.sql_mode.trim();
            if !mode.is_empty() {
                out.push(format!("SET SESSION sql_mode = {}", quote(mode)));
            }
        }
        Engine::Oracle => {
            // No session-wide read-only or timeout: the statement check and a
            // client-side cancel cover those.
            for (name, value) in &p.engine_settings.oracle.nls {
                let name = name.trim();
                if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                    out.push(format!("ALTER SESSION SET {} = {}", name.to_ascii_uppercase(), quote(value)));
                }
            }
        }
    }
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
pub const READ_ONLY_NOT_SET: &str = "Read-only mode could not be turned on.";
/// The session SQL left a read-write transaction open on a read-only
/// PostgreSQL profile (a connect failure's detail).
pub const READ_ONLY_TXN_OPEN: &str =
    "The connection’s session SQL left a transaction open that isn’t read-only. Remove BEGIN (or end the transaction) in the session SQL.";
/// Autocommit could not be turned off (a connect failure's detail).
pub const AUTOCOMMIT_NOT_OFF: &str = "Autocommit could not be turned off.";

/// The checks for `p`'s safety settings (see [`safety_statements`]).
/// `version` is the server's (`ServerInfo::version`): MariaDB before 11.1
/// names the read-only variable `tx_read_only`.
pub fn safety_checks(p: &ConnectionProfile, version: &str) -> Vec<SafetyCheck> {
    let mut out = Vec::new();
    match p.engine {
        Engine::Postgres if p.read_only => {
            out.push(SafetyCheck {
                sql: "SHOW default_transaction_read_only",
                expect: "on",
                restore: "SET SESSION CHARACTERISTICS AS TRANSACTION READ ONLY",
                detail: READ_ONLY_NOT_SET,
            });
            // The default covers later transactions only: one the profile's
            // SQL left open (BEGIN) stays read-write. Outside a transaction
            // this reads the default.
            out.push(SafetyCheck {
                sql: "SHOW transaction_read_only",
                expect: "on",
                restore: "SET SESSION CHARACTERISTICS AS TRANSACTION READ ONLY",
                detail: READ_ONLY_TXN_OPEN,
            });
        }
        Engine::MySql => {
            if p.read_only {
                out.push(SafetyCheck {
                    sql: if mariadb_before_11_1(version) {
                        "SELECT @@session.tx_read_only"
                    } else {
                        "SELECT @@session.transaction_read_only"
                    },
                    expect: "1",
                    restore: "SET SESSION TRANSACTION READ ONLY",
                    detail: READ_ONLY_NOT_SET,
                });
            }
            if p.confirms_commits() {
                out.push(SafetyCheck {
                    sql: "SELECT @@session.autocommit",
                    expect: "0",
                    restore: "SET SESSION autocommit = 0",
                    detail: AUTOCOMMIT_NOT_OFF,
                });
            }
        }
        _ => {}
    }
    out
}

/// Whether `version` (`MariaDB 10.11.6-MariaDB-…`) is a MariaDB older than 11.1.
fn mariadb_before_11_1(version: &str) -> bool {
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
        let script = "INSERT INTO t VALUES (1);\nALTER TABLE t ADD c INT;\nDELETE FROM t;";
        assert_eq!(implicit_commits(script, Engine::MySql), ["ALTER TABLE t ADD c INT"]);
        assert!(script_writes(script, Engine::MySql));
        assert!(!script_writes("SELECT 1; SHOW TABLES", Engine::MySql));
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
        // Not without confirm-commits.
        assert!(safety_statements(&ConnectionProfile::new(Engine::MySql)).is_empty());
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
