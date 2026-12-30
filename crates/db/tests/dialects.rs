//! Jnana reads a statement as the server does, and where it can't know how
//! the server reads it, as a write; what commits by itself is told the same
//! by every question.
//!
//! Not here: what a server then does (`live.rs`).

use jnana_db::gate::{unbounded_write_in, unbounded_write_on};
use jnana_db::sql::ServerSettings;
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
fn a_write_behind_with_or_explain_analyze_is_a_write() {
    for sql in [
        "WITH a AS (SELECT 1) SELECT * INTO new_t FROM a",
        "EXPLAIN ANALYZE EXECUTE p",
        "EXPLAIN (ANALYZE, BUFFERS) SELECT * INTO new_t FROM t",
        "EXPLAIN ANALYZE CREATE TABLE x AS SELECT 1",
        "EXPLAIN ANALYSE DELETE FROM t",
        "EXPLAIN ANALYZE WITH d AS (DELETE FROM t RETURNING *) SELECT * FROM d",
    ] {
        assert!(is_write(sql, Engine::Postgres), "{sql}");
    }
    for sql in ["WITH a AS (SELECT 1) SELECT * FROM a INTO OUTFILE '/tmp/x'", "DESCRIBE ANALYZE EXECUTE p"] {
        assert!(is_write(sql, Engine::MySql), "{sql}");
    }
    for sql in [
        "WITH a AS (SELECT 1) SELECT * FROM a",
        "EXPLAIN ANALYZE SELECT * FROM t",
        "EXPLAIN (ANALYZE) VALUES (1)",
        "EXPLAIN ANALYZE TABLE t",
        "EXPLAIN ANALYZE WITH a AS (SELECT 1) SELECT * FROM a",
        "EXPLAIN INSERT INTO t VALUES (1)",
    ] {
        assert!(!is_write(sql, Engine::Postgres), "{sql}");
    }
}

/// MariaDB's `SET STATEMENT … FOR` runs what follows `FOR`.
#[test]
fn what_follows_set_statement_for_is_judged() {
    let wrapped = |s: &str| format!("SET STATEMENT max_statement_time = 1 FOR {s}");
    assert!(!is_write(&wrapped("SELECT 1"), Engine::MySql));
    assert!(is_write(&wrapped("DELETE FROM t WHERE id = 1"), Engine::MySql));
    assert!(commits_implicitly(&wrapped("DROP TABLE t"), Engine::MySql));
    assert!(unbounded_write_on(&wrapped("DELETE FROM t"), Engine::MySql).is_some());
    assert_eq!(unbounded_write_on(&wrapped("DELETE FROM t WHERE id = 1"), Engine::MySql), None);
    // No statement to be found: a write.
    assert!(is_write("SET STATEMENT max_statement_time = 1", Engine::MySql));
}

#[test]
fn what_changes_the_server_at_once_opens_no_transaction() {
    for sql in ["SET GLOBAL max_connections = 10", "SET PERSIST max_connections = 10", "KILL 12", "RESET PERSIST"] {
        let verb = jnana_db::gate::takes_effect_at_once(sql, Engine::MySql).expect(sql);
        assert!(jnana_db::gate::leaves_transaction_open(&verb), "{sql}: {verb}");
        assert_eq!(jnana_db::session::TxnStep::with(sql, Engine::MySql, true), jnana_db::session::TxnStep::None, "{sql}");
        assert!(!commits_implicitly(sql, Engine::MySql), "{sql}");
    }
}

/// The session's own reading ends the statement: under `NO_BACKSLASH_ESCAPES`
/// the string ends at `\'`, and what follows is a statement of its own.
#[test]
fn a_script_is_cut_as_the_session_reads_it() {
    let script = r"INSERT INTO t VALUES ('C:\'); DELETE FROM u";
    let known = Some(ServerSettings { backslash_escapes: false, ansi_quotes: false });
    assert_eq!(jnana_db::sql::split_statements_in(script, Engine::MySql, known).len(), 2);
    assert_eq!(split_statements(script, Engine::MySql).len(), 1);
    // The WHERE check looks at every statement the server could read there.
    assert!(unbounded_write_on(script, Engine::MySql).is_some());
}

#[test]
fn table_and_values_into_a_file_write() {
    for sql in ["TABLE t INTO OUTFILE '/tmp/x'", "VALUES ROW(1) INTO OUTFILE '/tmp/x'"] {
        assert!(is_write(sql, Engine::MySql), "{sql}");
    }
    assert!(!is_write("TABLE t", Engine::MySql));
}

#[test]
fn a_hash_is_part_of_a_name_only_on_oracle() {
    let script = "SELECT a#it's the id\n, b FROM t; DELETE FROM u";
    assert_eq!(split_statements(script, Engine::MySql).len(), 2);
    assert_eq!(split_statements("SELECT a# FROM t; SELECT 1", Engine::Oracle), ["SELECT a# FROM t", "SELECT 1"]);
}

#[test]
fn a_hex_number_takes_no_exponent() {
    let script = "SELECT 0x1E-- it's\n; DELETE FROM t";
    assert_eq!(split_statements(script, Engine::MySql).len(), 2);
    assert_eq!(split_statements("SELECT 1e-5; SELECT 2", Engine::MySql).len(), 2);
    assert_eq!(split_statements("SELECT $é$ ; $é$; SELECT 2", Engine::Postgres).len(), 2);
}

/// Every prefix of texts with multi-byte letters, on every engine, lexes
/// without a panic into tokens that cover it.
#[test]
fn any_text_is_covered_by_its_tokens() {
    let texts = [
        "SELECT :année, ?é FROM été WHERE a = 'ñ\\'' -- ü\n/* ö */ \"ë\" `î` $é$ ß $é$ $1é 0xé 1eé N'é' E'é\\",
        "q'[é]' nq'{ü}' /*!80000 é */ @é #é a#é é$é; DELIMITER //\nSELECT é//\n/\né'é",
    ];
    for text in texts {
        for (end, _) in text.char_indices().chain([(text.len(), ' ')]) {
            let part = &text[..end];
            for engine in Engine::ALL {
                let mut at = 0;
                for t in jnana_db::sql::tokenize(part, engine) {
                    assert_eq!(t.start, at, "{engine:?}: {part:?}");
                    assert!(part.is_char_boundary(t.end), "{engine:?}: {part:?}");
                    at = t.end;
                }
                assert_eq!(at, part.len(), "{engine:?}: {part:?}");
                split_statements(part, engine);
                is_write(part, engine);
                unbounded_write_on(part, engine);
            }
        }
    }
}

#[test]
fn what_changes_the_mysql_server_is_a_write() {
    for sql in [
        "RESET MASTER",
        "RESET REPLICA ALL",
        "SET GLOBAL max_connections = 10",
        "SET @@global.read_only = 1",
        "SET SESSION sql_mode = '', PERSIST max_connections = 10",
        "SET PASSWORD = 'made-up'",
        "START REPLICA",
        "STOP REPLICA",
        "CHANGE REPLICATION SOURCE TO SOURCE_HOST = 'h'",
    ] {
        assert!(is_write(sql, Engine::MySql), "{sql}");
    }
    for sql in ["SET @x = @@global.max_connections", "SET SESSION sql_mode = 'ANSI'", "SET @a = 'GLOBAL'", "RESET QUERY CACHE"] {
        assert!(!is_write(sql, Engine::MySql), "{sql}");
    }
    for sql in ["START REPLICA", "STOP REPLICA", "CHANGE MASTER TO MASTER_HOST = 'h'", "RESET MASTER"] {
        assert!(commits_implicitly(sql, Engine::MySql), "{sql}");
    }
}

/// A string that never ends under one setting is not how the server reads it.
#[test]
fn an_escaped_quote_brings_no_question_and_no_write() {
    let known = |backslash_escapes| Some(ServerSettings { backslash_escapes, ansi_quotes: false });
    let my = r"UPDATE t SET note = 'it\'s' WHERE id = 1";
    let pg = r"UPDATE t SET p = 'C:\' WHERE id = 1";
    assert_eq!(unbounded_write_on(my, Engine::MySql), None);
    assert_eq!(unbounded_write_on(pg, Engine::Postgres), None);
    assert!(!is_write(r"SELECT 'it\'s put into use'", Engine::MySql));
    // Where the server's setting is known, only that reading counts.
    let both = r"UPDATE t SET a = '\' -- ' WHERE 1";
    assert!(unbounded_write_on(both, Engine::MySql).is_some());
    assert!(unbounded_write_in(both, Engine::MySql, known(false)).is_some());
    assert_eq!(unbounded_write_in(both, Engine::MySql, known(true)), None);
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

#[test]
fn a_statement_judged_a_write_is_not_labelled_a_read() {
    use jnana_db::StatementKind;
    for (engine, sql) in [
        (Engine::MySql, "SET STATEMENT max_statement_time = 1 FOR DELETE FROM t"),
        (Engine::Postgres, "WITH x AS (SELECT 1) SELECT * INTO copy FROM x"),
        (Engine::Postgres, "EXPLAIN ANALYZE EXECUTE stmt"),
        (Engine::MySql, "ANALYZE UPDATE t SET a = 1"),
        (Engine::MySql, "ANALYZE FORMAT=JSON DELETE FROM t"),
    ] {
        assert_eq!(engine.dialect().statement_kind(sql), StatementKind::Write, "{sql}");
    }
    assert_eq!(Engine::Postgres.dialect().statement_kind("EXPLAIN DELETE FROM t"), StatementKind::Read);
}

#[test]
fn a_mysql_plan_in_the_second_format_is_read_and_an_unknown_one_says_so() {
    let parse = |raw: &str| Engine::MySql.dialect().parse_plan(raw, false, false).unwrap();
    let plan = parse(
        r#"{"query_plan":{"operation":"Filter: (t.a > 1)","estimated_rows":3,"estimated_total_cost":0.5,
            "inputs":[{"operation":"Table scan on t","estimated_rows":9}]},"json_schema_version":"2.0"}"#,
    );
    assert_eq!((plan.root.op.as_str(), plan.root.detail.as_str(), plan.root.est_rows), ("Filter", "(t.a > 1)", Some(3.0)));
    assert_eq!(plan.root.children[0].op, "Table scan on t");
    assert!(parse(r#"{"something":1}"#).root.op.contains("isn’t read"));
    // MySQL 8.0's answer to Explain Analyze of a write.
    let refused = Engine::MySql.dialect().parse_plan("-> <not executable by iterator executor>\n", true, false).unwrap_err();
    assert!(refused.to_string().contains("can’t Explain Analyze"), "{refused}");
}
