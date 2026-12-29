//! The terminal cuts a script into the same pieces as the query tab, for
//! every text here.
//!
//! Not here: the lexing rules themselves (`dialects.rs`), client commands.

use jnana_db::Engine;
use jnana_db::console::{Console, Step};
use jnana_db::sql::split_statements;

const POSTGRES: &[&str] = &[
    "SELECT 1; SELECT 'a;b'; SELECT 2",
    "SELECT $$x;y$$; SELECT $é$ ; $é$; SELECT 2",
    "BEGIN; SELECT atomic FROM t; COMMIT",
    "CREATE FUNCTION f() RETURNS void LANGUAGE sql BEGIN ATOMIC DELETE FROM t; SELECT 1; END;\nSELECT 2",
    "CREATE OR REPLACE PROCEDURE p() LANGUAGE sql\nBEGIN ATOMIC\n  INSERT INTO t VALUES (CASE WHEN true THEN 1 END);\n  DELETE FROM t;\nEND;\nCALL p()",
    "CREATE RULE r AS ON INSERT TO t DO ALSO (DELETE FROM u; DELETE FROM v); SELECT 1",
];

const MYSQL: &[&str] = &[
    "SELECT 1; SELECT 'a;b'; SELECT 2",
    "BEGIN; UPDATE t SET a = 1; COMMIT",
    "DROP TABLE IF EXISTS a; SELECT 1",
    "SELECT 1e-5; SELECT 2",
    "BEGIN NOT ATOMIC SELECT 1; SELECT 2; END; SELECT 3",
    "CREATE PROCEDURE p() BEGIN IF 1 THEN DELETE FROM t; END IF; END;\nCALL p()",
    "CREATE FUNCTION g() RETURNS int RETURN 1; SELECT 1",
];

const ORACLE: &[&str] = &[
    "SELECT a# FROM t; SELECT 1 FROM dual;",
    "BEGIN NULL; END;\n/\nSELECT 1 FROM dual;",
    "DECLARE n NUMBER; BEGIN n := 1; END;\n/",
    "<<outer>>\nBEGIN NULL; END;\n/",
    "CREATE OR REPLACE EDITIONABLE PACKAGE p AS PROCEDURE q; END;\n/\nSELECT 2 FROM dual;",
    "WITH FUNCTION f RETURN NUMBER IS BEGIN DELETE FROM t; COMMIT; RETURN 1; END;\nSELECT f FROM dual;\n/\nSELECT 1 FROM dual;",
    "WITH PROCEDURE p IS BEGIN DELETE FROM t; COMMIT; END;\nSELECT 1 FROM dual\n/",
    "EXPLAIN PLAN FOR WITH FUNCTION f RETURN NUMBER IS BEGIN RETURN 1; END; SELECT f FROM dual\n/",
    "SELECT * FROM t START WITH procedure IS NULL CONNECT BY PRIOR a = b; SELECT 1 FROM dual;",
];

/// A program, then a `DELETE` that must stay its own statement: words a
/// column or an alias may be called (`begin`, `end`, `case`, `loop`), and a
/// body that is a bare `IF`.
const PROGRAM_THEN_DELETE: &[(Engine, &str)] = &[
    (Engine::MySql, "CREATE PROCEDURE p() BEGIN SELECT start, end FROM shifts; DELETE FROM log WHERE id = 1; END;\nDELETE FROM t"),
    (Engine::MySql, "CREATE TRIGGER tr BEFORE INSERT ON t FOR EACH ROW IF NEW.a > 1 THEN SET NEW.a = 1; DELETE FROM log; END IF;\nDELETE FROM t"),
    (Engine::MySql, "CREATE PROCEDURE p() BEGIN SELECT a AS begin FROM x; END; DELETE FROM t"),
    (Engine::MySql, "CREATE PROCEDURE p() BEGIN SELECT begin, s.end, s.case, x AS loop FROM s; END; DELETE FROM t"),
    (Engine::MySql, "CREATE PROCEDURE p() BEGIN SELECT CASE WHEN end > 1 THEN end ELSE begin END FROM s; END; DELETE FROM t"),
    (Engine::MySql, "CREATE PROCEDURE p() BEGIN DECLARE CONTINUE HANDLER FOR SQLEXCEPTION BEGIN SET @e = 1; END; SELECT 1; END; DELETE FROM t"),
    (Engine::MySql, "CREATE PROCEDURE p() SELECT a begin FROM x; DELETE FROM t"),
    (Engine::Postgres, "CREATE FUNCTION f() RETURNS int LANGUAGE sql BEGIN ATOMIC SELECT begin FROM shifts; END; DELETE FROM t"),
    (Engine::Postgres, "CREATE FUNCTION f() RETURNS int LANGUAGE sql BEGIN ATOMIC SELECT 1 AS end, 2 AS case, 3 AS begin; END; DELETE FROM t"),
    (Engine::Oracle, "SELECT begin, x AS declare FROM shifts;\nDELETE FROM t;"),
    (Engine::Oracle, "CREATE OR REPLACE PROCEDURE p AS BEGIN SELECT end_at INTO x FROM shifts; END;\n/\nDELETE FROM t;"),
];

#[test]
fn a_name_like_a_block_word_does_not_join_what_follows() {
    for (engine, script) in PROGRAM_THEN_DELETE {
        let cut = split_statements(script, *engine);
        assert_eq!(cut.len(), 2, "{engine:?}: {script}: {cut:?}");
        assert!(cut[1].starts_with("DELETE FROM t"), "{cut:?}");
        assert_eq!(sent(*engine, script), cut, "{engine:?}: {script}");
    }
}

#[test]
fn a_programs_create_is_told_from_other_statements() {
    use jnana_db::console::creates_program;
    assert!(creates_program("CREATE DEFINER = `root`@`%` PROCEDURE p() SELECT 1"));
    assert!(creates_program("CREATE OR REPLACE FUNCTION f() RETURNS int LANGUAGE sql RETURN 1"));
    assert!(!creates_program("CREATE TABLE trigger_log (a int)"));
    assert!(!creates_program("DROP PROCEDURE p"));
}

fn sent(engine: Engine, script: &str) -> Vec<String> {
    Console::new(engine)
        .parse_script(script)
        .into_iter()
        .filter_map(|step| match step {
            Step::Sql { text, .. } => Some(text),
            _ => None,
        })
        .collect()
}

#[test]
fn the_terminal_and_the_query_tab_cut_alike() {
    for (engine, corpus) in [(Engine::Postgres, POSTGRES), (Engine::MySql, MYSQL), (Engine::Oracle, ORACLE)] {
        for script in corpus {
            assert_eq!(sent(engine, script), split_statements(script, engine), "{engine:?}: {script}");
        }
    }
}

#[test]
fn a_query_with_declarations_is_one_statement_without_its_semicolon() {
    let script = "WITH FUNCTION f RETURN NUMBER IS BEGIN DELETE FROM t; COMMIT; END;\nSELECT f FROM dual;\n/";
    let whole = "WITH FUNCTION f RETURN NUMBER IS BEGIN DELETE FROM t; COMMIT; END;\nSELECT f FROM dual";
    assert_eq!(sent(Engine::Oracle, script), [whole]);
    assert_eq!(split_statements(script, Engine::Oracle), [whole]);
}

#[test]
fn nothing_of_an_unclosed_block_is_sent() {
    for (engine, script) in [
        (Engine::Postgres, "CREATE FUNCTION f() RETURNS void LANGUAGE sql BEGIN ATOMIC DELETE FROM t; SELECT 1"),
        (Engine::MySql, "BEGIN NOT ATOMIC DELETE FROM t; SELECT 1"),
        (Engine::Oracle, "WITH FUNCTION f RETURN NUMBER IS BEGIN DELETE FROM t; COMMIT;"),
    ] {
        assert_eq!(sent(engine, script), Vec::<String>::new(), "{script}");
        let steps = Console::new(engine).parse_script(script);
        assert!(matches!(steps.as_slice(), [Step::Error(said)] if said.starts_with("Not sent:")), "{script}: {steps:?}");
    }
}
