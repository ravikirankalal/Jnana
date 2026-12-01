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

fn words(stmt: &str, engine: Engine) -> Vec<String> {
    use sql::{TokenKind, tokenize};
    tokenize(stmt, engine)
        .into_iter()
        .filter(|t| matches!(t.kind, TokenKind::Keyword | TokenKind::Ident | TokenKind::Function | TokenKind::Type))
        .map(|t| stmt[t.start..t.end].to_ascii_uppercase())
        .collect()
}

/// Data-changing words inside a WITH or EXPLAIN (not REPLACE: also a function).
const DML: [&str; 4] = ["INSERT", "UPDATE", "DELETE", "MERGE"];

/// Classifies one statement (see [`StatementClass`]).
pub fn classify(stmt: &str, engine: Engine) -> StatementClass {
    let w = words(stmt, engine);
    let first = w.first().map(String::as_str).unwrap_or("");
    let second = w.get(1).map(String::as_str).unwrap_or("");
    let has_dml = || w.iter().skip(1).any(|x| DML.contains(&x.as_str()));
    match first {
        "" => StatementClass::Session,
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
pub fn implicit_commits(script: &str, engine: Engine) -> Vec<String> {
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

/// The session setup run after every connect and reconnect, in order:
/// read-only mode, statement timeout, engine settings, then the profile's
/// session SQL. `mariadb` picks MariaDB's timeout variable over MySQL's.
pub fn setup_statements(p: &ConnectionProfile, mariadb: bool) -> Vec<String> {
    let mut out = Vec::new();
    match p.engine {
        Engine::Postgres => {
            if p.read_only {
                out.push("SET SESSION CHARACTERISTICS AS TRANSACTION READ ONLY".into());
            }
            if let Some(t) = p.statement_timeout {
                out.push(format!("SET statement_timeout = {}", t.as_millis().max(1)));
            }
            let path = p.engine_settings.postgres.search_path.trim();
            if !path.is_empty() {
                out.push(format!("SET search_path TO {path}"));
            }
        }
        Engine::MySql => {
            if p.read_only {
                out.push("SET SESSION TRANSACTION READ ONLY".into());
            }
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
    out.extend(sql::split_statements(&p.session_sql, p.engine));
    out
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
        assert_eq!(setup_statements(&p, false), [
            "SET SESSION CHARACTERISTICS AS TRANSACTION READ ONLY",
            "SET statement_timeout = 30000",
            "SET search_path TO app, public",
            "SET ROLE reporting",
            "SET work_mem = '64MB'",
        ]);
        let mut m = ConnectionProfile::new(Engine::MySql);
        m.read_only = true;
        m.statement_timeout = Some(Duration::from_millis(1500));
        m.engine_settings.mysql.sql_mode = "STRICT_ALL_TABLES,ANSI_QUOTES".into();
        assert_eq!(setup_statements(&m, true), [
            "SET SESSION TRANSACTION READ ONLY",
            "SET SESSION max_statement_time = 1.500",
            "SET SESSION sql_mode = 'STRICT_ALL_TABLES,ANSI_QUOTES'",
        ]);
        assert_eq!(setup_statements(&m, false)[1], "SET SESSION max_execution_time = 1500");
        let mut o = ConnectionProfile::new(Engine::Oracle);
        o.read_only = true;
        o.engine_settings.oracle.nls = vec![
            ("nls_date_format".into(), "YYYY-MM-DD HH24:MI:SS".into()),
            ("bad name; drop".into(), "x".into()),
        ];
        assert_eq!(setup_statements(&o, false), ["ALTER SESSION SET NLS_DATE_FORMAT = 'YYYY-MM-DD HH24:MI:SS'"]);
        assert!(read_only_message("nfs-prod").starts_with("nfs-prod is read-only."));
    }
}
