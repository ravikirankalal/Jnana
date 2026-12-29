//! What reads by its words and can't be proven to only read.
//!
//! Not here: the refusal and the card (`live.rs`, the app's tests).

use jnana_db::Engine;
use jnana_db::unproven::{Answer, Judgement, Object, Opaque, Reference, Stamp, Unit, UserCode, Walk, judge, words};

fn code(owner: &str, name: &str, kind: &str) -> UserCode {
    UserCode { owner: owner.into(), name: name.into(), kind: kind.into(), target: None }
}

fn object(name: &str, kind: &str) -> Object {
    Object { owner: "APP".into(), name: name.into(), kind: kind.into() }
}

fn unit(name: &str, kind: &str, text: &str) -> Unit {
    Unit { owner: "APP".into(), name: name.into(), kind: kind.into(), text: text.into() }
}

/// Walks `root` with nothing below it but what its `units` name.
fn walked(root: Object, units: &[Unit], catalog: &[UserCode], references: &[Reference]) -> Option<Opaque> {
    let mut walk = Walk::new(root);
    while let Some(batch) = walk.next_batch() {
        let objects = walk.expand(batch, references);
        walk.read(&objects, units, catalog);
    }
    walk.verdict()
}

fn oracle(stmt: &str, catalog: &[UserCode]) -> Judgement {
    judge(stmt, Engine::Oracle, "APP", catalog)
}

#[test]
fn a_users_code_is_looked_at_however_it_is_called() {
    let catalog = [code("APP", "F", "FUNCTION"), code("APP", "PKG", "PACKAGE"), code("OTHER", "G", "FUNCTION")];
    for stmt in ["SELECT f() FROM dual", "SELECT f FROM dual", "SELECT app.f() FROM dual", "SELECT pkg.run(1) FROM dual", "SELECT * FROM TABLE(pkg.rows())", "SELECT other.g FROM dual"] {
        assert!(matches!(oracle(stmt, &catalog), Judgement::Look(_)), "{stmt}");
    }
    // Another schema's function is not what a bare name calls, and a column,
    // a built-in or a table tab's own SELECT names nothing.
    for stmt in ["SELECT g FROM dual", "SELECT nvl(a, 0), count(*) FROM t", "SELECT t.f FROM t", "SELECT * FROM app.orders"] {
        assert_eq!(oracle(stmt, &catalog), Judgement::Read, "{stmt}");
    }
}

#[test]
fn code_that_is_seen_and_plain_is_a_read() {
    let catalog = [code("APP", "F", "FUNCTION"), code("APP", "H", "FUNCTION")];
    let units = [
        unit("F", "FUNCTION", "FUNCTION f(n NUMBER) RETURN VARCHAR2 IS BEGIN dbms_output.put_line('x'); RETURN h || TO_CHAR(n); END;"),
        unit("H", "FUNCTION", "FUNCTION h RETURN VARCHAR2 IS BEGIN RETURN dbms_lob.substr('a', 1); END; -- EXECUTE IMMEDIATE"),
    ];
    assert_eq!(walked(object("F", "FUNCTION"), &units, &catalog, &[]), None);
    let view_refs = [];
    assert_eq!(walked(object("V", "VIEW"), &[], &catalog, &view_refs), None);
}

#[test]
fn code_that_could_change_something_says_why() {
    let catalog = [code("APP", "F", "FUNCTION"), code("APP", "H", "FUNCTION")];
    let why = |body: &str| {
        let units = [unit("F", "FUNCTION", body), unit("H", "FUNCTION", "FUNCTION h RETURN NUMBER IS PRAGMA AUTONOMOUS_TRANSACTION; BEGIN RETURN 1; END;")];
        walked(object("F", "FUNCTION"), &units, &catalog, &[]).map(|o| words("f", &o))
    };
    // Its own, or something it calls.
    assert_eq!(why("FUNCTION f RETURN NUMBER IS BEGIN RETURN h; END;").unwrap(), "f commits by itself, which read-only doesn’t stop.");
    for (body, said) in [
        ("FUNCTION f wrapped a000000 1 abcd", "wrapped"),
        ("FUNCTION f RETURN NUMBER IS BEGIN EXECUTE IMMEDIATE 'x'; RETURN 1; END;", "builds statements"),
        ("FUNCTION f RETURN NUMBER AS LANGUAGE JAVA NAME 'A.b() return int';", "isn’t PL/SQL"),
        ("FUNCTION f RETURN NUMBER IS n NUMBER; BEGIN SELECT a INTO n FROM t@far; RETURN n; END;", "database link"),
        ("FUNCTION f RETURN VARCHAR2 IS BEGIN RETURN utl_http.request('x'); END;", "utl_http.request"),
    ] {
        let why = why(body).unwrap_or_else(|| panic!("{body}"));
        assert!(why.starts_with("Jnana can’t see what f does (") && why.contains(said), "{why}");
    }
    // No source the session may see.
    assert!(matches!(walked(object("F", "FUNCTION"), &[], &catalog, &[]), Some(Opaque::Unseen(_))));
}

#[test]
fn what_commits_in_a_package_is_told_of_the_package() {
    use jnana_db::unproven::words_of;
    assert_eq!(
        words_of("lp.clean", &object("LP", "PACKAGE"), &Opaque::Commits),
        "lp.clean: its package LP commits by itself in places, which read-only doesn’t stop."
    );
    assert_eq!(words_of("f", &object("F", "FUNCTION"), &Opaque::Commits), words("f", &Opaque::Commits));
    // Another schema's package, listed, is looked at.
    let catalog = [code("LAB", "LP", "PACKAGE")];
    assert!(matches!(oracle("SELECT lab.lp.clean() FROM dual", &catalog), Judgement::Look(_)));
}

#[test]
fn a_remembered_answer_does_not_outlive_a_change() {
    let stamp = |name: &str, kind: &str, changed: &str| Stamp { owner: "APP".into(), name: name.into(), kind: kind.into(), changed: changed.into() };
    let reached = vec![("APP".to_string(), "PKG".to_string())];
    let answer = Answer::new(None, reached, vec![stamp("PKG", "PACKAGE", "1"), stamp("PKG", "PACKAGE BODY", "1")]);
    // Another object's row says nothing about this answer.
    assert!(answer.holds(&[stamp("PKG", "PACKAGE BODY", "1"), stamp("PKG", "PACKAGE", "1"), stamp("OTHER", "FUNCTION", "9")]));
    // Changed, dropped, or something new under the name.
    assert!(!answer.holds(&[stamp("PKG", "PACKAGE", "1"), stamp("PKG", "PACKAGE BODY", "2")]));
    assert!(!answer.holds(&[stamp("PKG", "PACKAGE", "1")]));
    assert!(!answer.holds(&[stamp("PKG", "PACKAGE", "1"), stamp("PKG", "PACKAGE BODY", "1"), stamp("PKG", "SYNONYM", "1")]));
}

#[test]
fn a_list_over_ten_minutes_old_is_waited_for() {
    use jnana_db::unproven::{ListUse, list_use};
    let at = |minutes: u64| list_use(std::time::Duration::from_secs(minutes * 60));
    assert_eq!((at(0), at(4), at(5), at(9), at(10), at(60)), (
        ListUse::AsItIs,
        ListUse::AsItIs,
        ListUse::AndReadAgain,
        ListUse::AndReadAgain,
        ListUse::Wait,
        ListUse::Wait,
    ));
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
        assert!(matches!(oracle(stmt, &[]), Judgement::Write(_)), "{stmt}");
    }
    for stmt in ["SELECT dbms_lob.substr(body, 10) FROM t", "SELECT dbms_metadata.get_ddl('TABLE', 'T') FROM dual", "SELECT dbms_random.value FROM dual", "SELECT a(+) FROM t"] {
        assert_eq!(oracle(stmt, &[]), Judgement::Read, "{stmt}");
    }
}

#[test]
fn a_function_over_a_database_link_is_caught_and_a_table_is_not() {
    for stmt in [
        "SELECT f@remote(1) FROM dual",
        "SELECT app.f@remote(1) FROM dual",
        "SELECT pkg.f@remote (1) FROM dual",
        "SELECT \"f\"@remote(1) FROM dual",
        "SELECT f@db.example.com(1) FROM dual",
        "SELECT f@remote FROM dual",
        "SELECT * FROM TABLE(pkg.rows@remote())",
    ] {
        let Judgement::Write(why) = oracle(stmt, &[]) else { panic!("{stmt}: a read") };
        assert!(why.contains("database link"), "{why}");
    }
    for stmt in [
        "SELECT * FROM t@remote",
        "SELECT a, b FROM app.t@db.example.com x, u@remote WHERE x.a = 1",
        "SELECT * FROM t@remote WHERE a IN (SELECT a FROM u@remote)",
    ] {
        assert_eq!(oracle(stmt, &[]), Judgement::Read, "{stmt}");
    }
}

#[test]
fn postgresql_functions_that_act_outside_the_transaction_are_named() {
    for stmt in ["SELECT dblink_exec('dbname=x', 'DELETE FROM t')", "SELECT pg_terminate_backend(1)"] {
        assert!(matches!(judge(stmt, Engine::Postgres, "", &[]), Judgement::Write(_)), "{stmt}");
    }
    let catalog = [code("", "py_delete", "plpython3u")];
    let Judgement::Write(why) = judge("SELECT public.py_delete()", Engine::Postgres, "", &catalog) else { panic!("a read") };
    assert_eq!(why, "Jnana can’t see what public.py_delete does (it is written in plpython3u), so it may change data.");
    assert_eq!(judge("SELECT py_delete FROM t", Engine::Postgres, "", &catalog), Judgement::Read);
}
