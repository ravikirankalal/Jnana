//! What reads by its words and can't be proven to only read.
//!
//! Not here: the refusal and the card (`live.rs`, the app's tests).

use jnana_db::Engine;
use jnana_db::unproven::{UserCode, names_to_look_up, why_not_a_read};

fn code(owner: &str, name: &str, kind: &str) -> UserCode {
    UserCode { owner: owner.into(), name: name.into(), kind: kind.into(), synonym_for: None }
}

fn oracle(stmt: &str, found: &[UserCode]) -> Option<String> {
    why_not_a_read(stmt, Engine::Oracle, "APP", found)
}

#[test]
fn a_users_function_is_not_proven_to_read_however_it_is_called() {
    let found = [code("APP", "F", "FUNCTION"), code("APP", "PKG", "PACKAGE"), code("OTHER", "G", "FUNCTION")];
    for stmt in ["SELECT f() FROM dual", "SELECT f FROM dual", "SELECT app.f() FROM dual", "SELECT pkg.run(1) FROM dual", "SELECT * FROM TABLE(pkg.rows())", "SELECT other.g FROM dual"] {
        let why = oracle(stmt, &found).unwrap_or_else(|| panic!("{stmt}"));
        assert!(why.contains("may change data: Oracle runs functions with their own transactions"), "{why}");
    }
    // Another schema's function is not what a bare name calls, and a column
    // or a built-in is none.
    for stmt in ["SELECT g FROM dual", "SELECT nvl(a, 0), count(*) FROM t", "SELECT t.f FROM t"] {
        assert_eq!(oracle(stmt, &found), None, "{stmt}");
    }
    assert!(names_to_look_up("SELECT app.f FROM dual", Engine::Oracle).contains(&"F".to_string()));
}

#[test]
fn oracle_statements_that_change_something_need_no_lookup() {
    for stmt in [
        "WITH FUNCTION f RETURN NUMBER IS BEGIN RETURN 1; END; SELECT f FROM dual",
        "SELECT * FROM t FOR UPDATE",
        "SELECT s.NEXTVAL FROM dual",
        "SELECT utl_http.request('http://x') FROM dual",
        "SELECT sys.dbms_xmlgen.getxml('select 1 from dual') FROM dual",
        "SELECT f@remote(1) FROM dual",
    ] {
        assert!(oracle(stmt, &[]).is_some(), "{stmt}");
    }
    for stmt in ["SELECT dbms_lob.substr(body, 10) FROM t", "SELECT dbms_metadata.get_ddl('TABLE', 'T') FROM dual", "SELECT dbms_random.value FROM dual", "SELECT a(+) FROM t"] {
        assert_eq!(oracle(stmt, &[]), None, "{stmt}");
    }
}

#[test]
fn postgresql_functions_that_act_outside_the_transaction_are_named() {
    for stmt in ["SELECT dblink_exec('dbname=x', 'DELETE FROM t')", "SELECT pg_terminate_backend(1)"] {
        assert!(why_not_a_read(stmt, Engine::Postgres, "", &[]).is_some(), "{stmt}");
    }
    let found = [code("", "py_delete", "FUNCTION")];
    assert!(why_not_a_read("SELECT public.py_delete()", Engine::Postgres, "", &found).is_some());
    assert_eq!(why_not_a_read("SELECT py_delete FROM t", Engine::Postgres, "", &found), None);
}
