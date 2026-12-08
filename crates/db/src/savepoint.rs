//! Dry runs inside an open transaction (phase 14e): the statement runs under
//! a savepoint and is undone with `ROLLBACK TO SAVEPOINT`, so the outer
//! transaction's earlier writes stay as they were.
//!
//! The sequence a caller sends, each as its own statement:
//!
//! 1. the `open` of [`savepoint_wrap`];
//! 2. the statement (and the preview SELECT);
//! 3. the `undo` of [`savepoint_wrap`], also after the statement failed (on
//!    PostgreSQL it clears the transaction's aborted state);
//! 4. [`savepoint_release`], where it gives a statement.
//!
//! The session rewinds its counts of the open transaction (writes, rows
//! changed, pending DDL) on `ROLLBACK TO SAVEPOINT`, so a dry run's writes
//! never count, whoever sends them.
//!
//! Refuse first what a savepoint cannot undo: [`commits_implicitly`]
//! statements, and transaction control ([`StatementClass::Transaction`]:
//! COMMIT, ROLLBACK, another SAVEPOINT…), which would end or reshape the
//! transaction.
//!
//! **RELEASE.** `ROLLBACK TO SAVEPOINT` keeps the savepoint on every engine.
//! PostgreSQL and MySQL/MariaDB then get `RELEASE SAVEPOINT`, so the
//! savepoint does not linger until the transaction ends (on PostgreSQL a
//! second `SAVEPOINT jnana_dry` would otherwise stack another one, and every
//! savepoint is a subtransaction the server keeps). Oracle has no RELEASE; a
//! savepoint of the same name replaces the old one, so nothing piles up, and
//! it goes with the COMMIT or ROLLBACK.

use crate::Engine;
use crate::safety::{StatementClass, classify, implicit_commit, words};

/// The savepoint name Jnana's dry runs use.
pub const DRY_RUN_SAVEPOINT: &str = "jnana_dry";

/// The statements that open a savepoint `name` and undo back to it on
/// `engine`: `(open, undo)`. `name` must be a plain identifier (letters,
/// digits, `_`, not starting with a digit); it is written unquoted. Send
/// [`savepoint_release`] after `undo`.
pub fn savepoint_wrap(engine: Engine, name: &str) -> (String, String) {
    debug_assert!(plain_identifier(name), "savepoint name {name:?} must be a plain identifier");
    // The same text on the three engines; the match keeps it a per-engine
    // decision.
    match engine {
        Engine::Postgres | Engine::MySql | Engine::Oracle => (format!("SAVEPOINT {name}"), format!("ROLLBACK TO SAVEPOINT {name}")),
    }
}

/// The statement that drops savepoint `name` after its `undo` (see the
/// module notes): `RELEASE SAVEPOINT name` on PostgreSQL and MySQL/MariaDB,
/// `None` on Oracle, which has no RELEASE.
pub fn savepoint_release(engine: Engine, name: &str) -> Option<String> {
    debug_assert!(plain_identifier(name), "savepoint name {name:?} must be a plain identifier");
    match engine {
        Engine::Postgres | Engine::MySql => Some(format!("RELEASE SAVEPOINT {name}")),
        Engine::Oracle => None,
    }
}

/// Whether `sql` (one statement) commits an open transaction by itself, so
/// a savepoint cannot undo it and a dry run inside a transaction must refuse
/// it (`transaction_open`).
///
/// - **PostgreSQL:** never; its DDL is transactional. (Statements that
///   cannot run in a transaction at all, like VACUUM, fail instead; see
///   [`crate::safety::outside_transaction_verb`].)
/// - **MySQL/MariaDB:** DDL and `LOCK`/`UNLOCK TABLES` (as
///   [`implicit_commit`]), plus `BEGIN`/`START TRANSACTION`, `SET autocommit
///   = 1`, and the table maintenance and cache statements (`ANALYZE`,
///   `CHECK`, `CHECKSUM`… `TABLE`, `FLUSH`, `RESET`, `CACHE INDEX`, `LOAD
///   INDEX`).
/// - **Oracle:** DDL (as [`implicit_commit`]), plus `ANALYZE`, which Oracle
///   runs as DDL.
pub fn commits_implicitly(sql: &str, engine: Engine) -> bool {
    if implicit_commit(sql, engine) {
        return true;
    }
    let w = words(sql, engine);
    let at = |i: usize| w.get(i).map(String::as_str).unwrap_or("");
    match engine {
        Engine::Postgres => false,
        Engine::MySql => {
            let table_maintenance = matches!(at(0), "ANALYZE" | "CHECK" | "CHECKSUM")
                && (at(1) == "TABLE" || (matches!(at(1), "NO_WRITE_TO_BINLOG" | "LOCAL") && at(2) == "TABLE"));
            let opens = classify(sql, engine) == StatementClass::Transaction && matches!(at(0), "BEGIN" | "START");
            table_maintenance
                || opens
                || matches!(at(0), "FLUSH")
                || (at(0) == "RESET" && at(1) != "PERSIST")
                || (at(0) == "CACHE" && at(1) == "INDEX")
                || (at(0) == "LOAD" && at(1) == "INDEX")
                || engine.dialect().switches_autocommit_on(sql)
        }
        Engine::Oracle => at(0) == "ANALYZE",
    }
}

fn plain_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn savepoint_text_per_engine() {
        for engine in Engine::ALL {
            let (open, undo) = savepoint_wrap(engine, DRY_RUN_SAVEPOINT);
            assert_eq!(open, "SAVEPOINT jnana_dry", "{engine:?}");
            assert_eq!(undo, "ROLLBACK TO SAVEPOINT jnana_dry", "{engine:?}");
            assert_eq!(classify(&open, engine), StatementClass::Transaction, "{engine:?}");
            assert_eq!(classify(&undo, engine), StatementClass::Transaction, "{engine:?}");
            assert!(!commits_implicitly(&open, engine) && !commits_implicitly(&undo, engine), "{engine:?}");
        }
        assert_eq!(savepoint_release(Engine::Postgres, "jnana_dry").as_deref(), Some("RELEASE SAVEPOINT jnana_dry"));
        assert_eq!(savepoint_release(Engine::MySql, "jnana_dry").as_deref(), Some("RELEASE SAVEPOINT jnana_dry"));
        assert_eq!(savepoint_release(Engine::Oracle, "jnana_dry"), None, "Oracle has no RELEASE");
        assert!(plain_identifier("jnana_dry") && plain_identifier("_a1"));
        assert!(!plain_identifier("") && !plain_identifier("1a") && !plain_identifier("a b") && !plain_identifier("a\"b"));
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
