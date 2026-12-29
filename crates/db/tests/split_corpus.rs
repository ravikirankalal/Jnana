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
