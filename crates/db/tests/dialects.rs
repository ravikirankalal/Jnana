//! Jnana reads a statement as the server does, and where it can't know how
//! the server reads it, as a write; what commits by itself is told the same
//! by every question.
//!
//! Not here: what a server then does (`live.rs`).

use jnana_db::gate::unbounded_write_on;
use jnana_db::safety::{classify, is_write};
use jnana_db::sql::{TxnEffect, split_statements, txn_effect};
use jnana_db::{Engine, StatementClass, commits_implicitly};

fn pieces(sql: &str, engine: Engine) -> usize {
    split_statements(sql, engine).len()
}

fn reads(sql: &str, engine: Engine) -> bool {
    classify(sql, engine) == StatementClass::Read
}

#[test]
fn two_dashes_are_a_comment_to_mysql_only_before_a_space() {
    assert_eq!(split_statements("SELECT 1--1; DELETE FROM t", Engine::MySql), ["SELECT 1--1", "DELETE FROM t"]);
    assert_eq!(pieces("SELECT 1 -- 1; DELETE FROM t", Engine::MySql), 1);
    assert_eq!(pieces("SELECT 1 --\t1; DELETE FROM t", Engine::MySql), 1);
    assert!(reads("SELECT 1--1", Engine::MySql));
    for engine in [Engine::Postgres, Engine::Oracle] {
        assert_eq!(pieces("SELECT 1--1; DELETE FROM t", engine), 1, "{engine:?}");
    }
}

/// Every way to a server cuts its statements here (query tab, terminal,
/// agents' runs, Explain, Fetch more): what is sent is what was typed. A
/// `--1` once cut a `DELETE` short, and another row went.
#[test]
fn what_is_sent_is_the_users_text_whole() {
    for sql in [
        "DELETE FROM t WHERE v = 2--1",
        "UPDATE t SET v = 10--1 WHERE v = 2",
        "SELECT * FROM t WHERE v = 2--1 LIMIT 10",
        "DELETE FROM t WHERE v = 2 --1",
    ] {
        let script = format!("{sql};\nSELECT 1; -- done");
        assert_eq!(split_statements(&script, Engine::MySql), [sql, "SELECT 1"], "{sql}");
        let at = jnana_db::sql::statement_at(&script, 3, Engine::MySql).expect("a statement");
        assert_eq!(&script[at], sql);
    }
}

#[test]
fn analyze_table_is_asked_about_before_it_commits() {
    for sql in ["ANALYZE TABLE t", "ANALYZE NO_WRITE_TO_BINLOG TABLE t", "OPTIMIZE TABLE t", "FLUSH TABLES"] {
        assert!(jnana_db::gate::takes_effect_at_once(sql, Engine::MySql).is_some(), "{sql}");
    }
    assert_eq!(jnana_db::gate::takes_effect_at_once("CREATE TEMPORARY TABLE x (i int)", Engine::MySql), None);
}

#[test]
fn a_comment_right_after_an_operator_is_still_a_comment() {
    for engine in Engine::ALL {
        let sql = "SELECT a=/*'*/ 1; DELETE FROM t; -- '";
        assert_eq!(pieces(sql, engine), 2, "{engine:?}");
        assert!(reads("SELECT a=/*'*/ 1", engine), "{engine:?}");
    }
}

#[test]
fn a_lone_return_ends_postgresqls_comment() {
    assert_eq!(pieces("SELECT 1; -- x\rDELETE FROM t", Engine::Postgres), 2);
    assert_eq!(pieces("SELECT 1; -- x\rDELETE FROM t", Engine::MySql), 1);
}

#[test]
fn what_a_server_setting_could_make_a_write_is_a_write() {
    // MySQL with NO_BACKSLASH_ESCAPES, then with ANSI_QUOTES.
    assert!(is_write(r"SELECT 'a\'; DELETE FROM t; -- '", Engine::MySql));
    assert!(is_write(r#"SELECT "a\" ; DELETE FROM t; -- ""#, Engine::MySql));
    // PostgreSQL with standard_conforming_strings off.
    assert!(is_write(r"SELECT 'a\'' ; DELETE FROM t; --'", Engine::Postgres));
    // And what stays a read under every one of them.
    assert!(reads(r"SELECT 'it\'s; fine'", Engine::MySql));
    assert!(reads(r#"SELECT "a;b""#, Engine::MySql));
    assert!(reads(r"SELECT 'a\\;b'", Engine::MySql));
    assert!(reads(r"SELECT 'C:\' AS p, ';x' AS q", Engine::Postgres));
    assert!(reads(r"SELECT E'a\';b'", Engine::Postgres));
    assert!(reads(r"SELECT U&'d\0061t;a'", Engine::Postgres));
}

#[test]
fn what_mysql_runs_from_a_comment_is_read() {
    assert!(is_write("SELECT /*! '*/' ; DELETE FROM t; */", Engine::MySql));
    assert!(is_write("SELECT 1 /*!50000 ; DELETE FROM t */", Engine::MySql));
    assert!(reads("SELECT /*! 1 */", Engine::MySql));
    assert!(reads("SELECT /*+ MAX_EXECUTION_TIME(1) */ 1", Engine::MySql));
    assert!(reads("SELECT /* ; DELETE FROM t */ 1", Engine::MySql));
}

#[test]
fn quotes_and_comments_as_each_engine_has_them() {
    assert_eq!(pieces("SELECT $a$;$a$; SELECT 2", Engine::Postgres), 2);
    assert!(reads("SELECT $q$;DELETE FROM t$q$", Engine::Postgres));
    assert_eq!(pieces("SELECT /* a /* b */ ; */ 1", Engine::Postgres), 1);
    assert_eq!(pieces("SELECT /* a /* b */ ; 1", Engine::MySql), 2);
    assert_eq!(pieces("SELECT /* a /* b */ ; 1", Engine::Oracle), 2);
    assert_eq!(pieces("SELECT q'[a';b]' FROM dual", Engine::Oracle), 1);
    assert_eq!(pieces("SELECT nq'[a';b]' FROM dual", Engine::Oracle), 1);
}

#[test]
fn an_update_without_where_on_any_reading_is_asked_about() {
    assert!(unbounded_write_on("DELETE FROM t # WHERE id = 1", Engine::MySql).is_some());
    assert!(unbounded_write_on(r"UPDATE t SET a = '\' -- ' WHERE 1", Engine::MySql).is_some());
    assert_eq!(unbounded_write_on("DELETE FROM t WHERE id = 1--1", Engine::MySql), None);
    assert_eq!(unbounded_write_on(r"DELETE FROM t WHERE p = 'C:\'", Engine::Postgres), None);
    assert_eq!(unbounded_write_on("DELETE FROM t WHERE id # 1 = 0", Engine::Postgres), None);
}

#[test]
fn what_commits_by_itself_is_one_list() {
    for sql in [
        "ANALYZE TABLE t",
        "OPTIMIZE TABLE t",
        "CHECK TABLE t",
        "REPAIR TABLE t",
        "FLUSH TABLES",
        "GRANT SELECT ON s.* TO 'u'@'%'",
        "REVOKE SELECT ON s.* FROM 'u'@'%'",
        "SET PASSWORD = 'made-up'",
        "LOCK TABLES t WRITE",
        "CREATE TABLE x (i int)",
    ] {
        assert_eq!(txn_effect(sql, Engine::MySql), TxnEffect::Closes, "{sql}");
        assert!(commits_implicitly(sql, Engine::MySql), "{sql}");
    }
    for sql in [
        "CREATE TEMPORARY TABLE x (i int)",
        "CREATE OR REPLACE TEMPORARY TABLE x (i int)",
        "DROP TEMPORARY TABLE x",
        "ANALYZE SELECT 1",
        "SET @a = 1",
        "DEALLOCATE PREPARE s",
        "DROP PREPARE s",
        "RESET PERSIST",
        "UPDATE t SET a = 1",
    ] {
        assert_eq!(txn_effect(sql, Engine::MySql), TxnEffect::None, "{sql}");
        assert!(!commits_implicitly(sql, Engine::MySql), "{sql}");
    }
}

#[test]
fn a_begin_atomic_body_is_one_statement_with_its_create() {
    let body = "CREATE OR REPLACE FUNCTION f(a int) RETURNS int LANGUAGE sql BEGIN ATOMIC \
                SELECT CASE WHEN a > 0 THEN 1 ELSE 2 END; \
                SELECT CASE a WHEN 1 THEN CASE WHEN true THEN 1 END END AS \"end\"; END";
    assert_eq!(split_statements(&format!("{body}; SELECT 1"), Engine::Postgres), [body, "SELECT 1"]);
    assert_eq!(pieces("BEGIN; SELECT atomic FROM t; COMMIT", Engine::Postgres), 3);
    assert_eq!(pieces("CREATE TABLE t (atomic int); SELECT 1", Engine::Postgres), 2);
}
