//! Which statements commit an open transaction by themselves, per engine
//! ([`commits_implicitly`]): the ones `ROLLBACK` can no longer take back.
//!
//! Not here: classifying a statement as a read or a write, or the gate's
//! questions (`safety`, `gate`); counting a transaction's writes across the
//! user's own savepoints (`session`).

use crate::Engine;
use crate::safety::{StatementClass, classify, implicit_commit, words};

/// Whether `sql` (one statement) commits an open transaction by itself, so
/// a rollback cannot undo it.
///
/// - **PostgreSQL:** only statements that cannot run in a transaction, like
///   VACUUM ([`crate::safety::outside_transaction_verb`]; refused inside
///   one, sent as they are outside). Its DDL is transactional.
/// - **MySQL/MariaDB:** [`implicit_commit`]'s list, plus `BEGIN`/`START
///   TRANSACTION` and `SET autocommit = 1`.
/// - **Oracle:** DDL (as [`implicit_commit`]), plus `ANALYZE`, which Oracle
///   runs as DDL.
pub fn commits_implicitly(sql: &str, engine: Engine) -> bool {
    if implicit_commit(sql, engine) {
        return true;
    }
    let w = words(sql, engine);
    let at = |i: usize| w.get(i).map(String::as_str).unwrap_or("");
    match engine {
        Engine::Postgres => crate::safety::outside_transaction_verb(sql, engine).is_some(),
        Engine::MySql => {
            let opens = classify(sql, engine) == StatementClass::Transaction && matches!(at(0), "BEGIN" | "START");
            opens || engine.dialect().switches_autocommit_on(sql)
        }
        Engine::Oracle => at(0) == "ANALYZE",
    }
}

/// What a statement does that no rollback takes back, for the words said of
/// it: each with its verb.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Irreversible {
    /// Commits by itself, the open transaction with it.
    Commits(String),
    /// Takes effect at once and commits nothing (`SET GLOBAL`, `KILL`,
    /// Oracle's `ALTER SYSTEM`).
    Alone(String),
    /// PostgreSQL's statements that run only outside a transaction
    /// (`VACUUM`): refused while one is open.
    Outside(String),
}

/// What `sql` (one statement) does that no rollback takes back, if anything.
pub fn irreversible(sql: &str, engine: Engine) -> Option<Irreversible> {
    if let Some(verb) = crate::safety::outside_transaction_verb(sql, engine) {
        return Some(Irreversible::Outside(verb));
    }
    let verb = crate::gate::takes_effect_at_once(sql, engine);
    if commits_implicitly(sql, engine) {
        return Some(Irreversible::Commits(verb.unwrap_or_else(|| crate::sql::first_keyword(sql))));
    }
    verb.filter(|v| crate::gate::leaves_transaction_open(v)).map(Irreversible::Alone)
}

/// Whether `sql`, one of MySQL's committing list, commits nothing on the
/// server of `server_version` (MariaDB says so in it).
/// For what is told after it ran only: the question before it is the list's.
pub(crate) fn commits_nothing_on(sql: &str, server_version: &str) -> bool {
    server_version.to_ascii_lowercase().contains("mariadb") && crate::engine::mysql::dialect::commits_nothing_on_mariadb(sql)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_takes_effect_at_once_is_told_apart_from_what_commits() {
        use Irreversible::{Alone, Commits, Outside};
        for (sql, engine, said) in [
            ("PURGE BINARY LOGS BEFORE NOW()", Engine::MySql, Some(Alone("PURGE BINARY LOGS".into()))),
            ("SET GLOBAL read_only = 1", Engine::MySql, Some(Alone("SET GLOBAL".into()))),
            ("KILL 7", Engine::MySql, Some(Alone("KILL".into()))),
            ("SHUTDOWN", Engine::MySql, Some(Alone("SHUTDOWN".into()))),
            ("ALTER SYSTEM FLUSH SHARED_POOL", Engine::Oracle, Some(Alone("ALTER SYSTEM".into()))),
            ("VACUUM t", Engine::Postgres, Some(Outside("VACUUM".into()))),
            ("CREATE DATABASE d", Engine::Postgres, Some(Outside("CREATE DATABASE".into()))),
            ("ALTER SYSTEM SET work_mem = '1MB'", Engine::Postgres, Some(Outside("ALTER SYSTEM".into()))),
            ("CREATE INDEX CONCURRENTLY i ON t (a)", Engine::Postgres, Some(Outside("CREATE INDEX CONCURRENTLY".into()))),
            ("DROP TABLE t", Engine::MySql, Some(Commits("DROP TABLE".into()))),
            ("DROP TABLE t", Engine::Postgres, None),
            ("UPDATE t SET a = 1", Engine::Oracle, None),
        ] {
            assert_eq!(irreversible(sql, engine), said, "{sql}");
        }
    }

    #[test]
    fn the_list_is_each_servers_own() {
        assert!(!commits_implicitly("PURGE BINARY LOGS BEFORE NOW()", Engine::MySql));
        for sql in ["CHANGE MASTER TO master_host = 'x'", "START SLAVE", "CACHE INDEX t IN default", "LOAD INDEX INTO CACHE t"] {
            assert!(commits_nothing_on(sql, "MariaDB 11.4.2-MariaDB"), "{sql}");
            assert!(!commits_nothing_on(sql, "MySQL 8.4.0"), "{sql}");
        }
        assert!(!commits_nothing_on("CREATE TABLE t (a int)", "MariaDB 11.4.2"));
    }

    #[test]
    fn postgres_ddl_is_transactional() {
        for sql in [
            "CREATE TABLE t (id int)",
            "ALTER TABLE orders ADD COLUMN note text",
            "DROP TABLE t",
            "TRUNCATE orders",
            "LOCK TABLE orders IN EXCLUSIVE MODE",
            "ANALYZE orders",
            "UPDATE orders SET status = 'x'",
        ] {
            assert!(!commits_implicitly(sql, Engine::Postgres), "{sql}");
        }
    }

    #[test]
    fn mysql_ddl_and_friends_commit() {
        for sql in [
            "CREATE TABLE t (id int)",
            "ALTER TABLE orders ADD COLUMN note text",
            "DROP TABLE t",
            "TRUNCATE TABLE orders",
            "RENAME TABLE a TO b",
            "CREATE INDEX i ON orders (status)",
            "GRANT SELECT ON shop.* TO 'u'@'%'",
            "LOCK TABLES orders WRITE",
            "UNLOCK TABLES",
            "BEGIN",
            "START TRANSACTION",
            "SET autocommit = 1",
            "ANALYZE TABLE orders",
            "ANALYZE NO_WRITE_TO_BINLOG TABLE orders",
            "CHECK TABLE orders",
            "OPTIMIZE TABLE orders",
            "FLUSH PRIVILEGES",
            "/*!50000 CREATE TABLE t (id int) */",
        ] {
            assert!(commits_implicitly(sql, Engine::MySql), "{sql}");
        }
        for sql in [
            "UPDATE orders SET status = 'x'",
            "INSERT INTO t VALUES (1)",
            "DELETE FROM t",
            "SELECT * FROM orders",
            "SAVEPOINT a",
            "ROLLBACK TO SAVEPOINT a",
            "SET autocommit = 0",
            "SET @x = 1",
            "ANALYZE SELECT * FROM orders",
            "RESET PERSIST",
        ] {
            assert!(!commits_implicitly(sql, Engine::MySql), "{sql}");
        }
    }

    #[test]
    fn oracle_ddl_commits() {
        for sql in [
            "CREATE TABLE t (id NUMBER)",
            "ALTER TABLE orders ADD (note VARCHAR2(100))",
            "DROP TABLE t PURGE",
            "TRUNCATE TABLE orders",
            "COMMENT ON TABLE orders IS 'x'",
            "GRANT SELECT ON orders TO scott",
            "ANALYZE TABLE orders COMPUTE STATISTICS",
        ] {
            assert!(commits_implicitly(sql, Engine::Oracle), "{sql}");
        }
        for sql in [
            "UPDATE orders SET status = 'x'",
            "BEGIN UPDATE orders SET status = 'x'; END;",
            "SELECT * FROM orders",
            "SAVEPOINT a",
            "ROLLBACK TO SAVEPOINT a",
            "ALTER SESSION SET NLS_DATE_FORMAT = 'YYYY-MM-DD'",
            "LOCK TABLE orders IN EXCLUSIVE MODE",
        ] {
            assert!(!commits_implicitly(sql, Engine::Oracle), "{sql}");
        }
    }
}
