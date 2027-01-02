use super::*;
use super::scan::{End, Unit};

fn pg() -> Console {
    Console::new(Engine::Postgres)
}

fn my() -> Console {
    let mut c = Console::new(Engine::MySql);
    c.set_server_version("11.4.4-MariaDB");
    c
}

fn ora() -> Console {
    Console::new(Engine::Oracle)
}

fn sql(text: &str) -> Step {
    Step::Sql { text: text.into(), expanded: false, output: None }
}

// -- Prompts ----------------------------------------------------------------

#[test]
fn prompts_are_the_clients_own() {
    let s = PromptState { database: Some("nfs".into()), user: "nfs_ops".into(), in_txn: false, superuser: false };
    let mut c = pg();
    assert_eq!(c.prompt(&s), "nfs=>");
    assert_eq!(c.prompt(&PromptState { in_txn: true, ..s.clone() }), "nfs=*>");
    c.failed = true;
    assert_eq!(c.prompt(&PromptState { in_txn: true, ..s.clone() }), "nfs=!>");
    assert_eq!(pg().prompt(&PromptState { superuser: true, ..s.clone() }), "nfs=#");
    assert_eq!(pg().continuation_prompt(&s, "SELECT 1"), "nfs->");
    assert_eq!(pg().continuation_prompt(&s, "SELECT 'a"), "nfs'>");
    assert_eq!(pg().continuation_prompt(&s, "SELECT (1"), "nfs(>");

    let shop = PromptState { database: Some("shop".into()), ..PromptState::default() };
    assert_eq!(my().prompt(&shop), "MariaDB [shop]>");
    assert_eq!(my().prompt(&PromptState::default()), "MariaDB [(none)]>");
    assert_eq!(my().continuation_prompt(&shop, "SELECT 1"), "    ->");
    assert_eq!(my().continuation_prompt(&shop, "SELECT \"a"), "    \">");
    let mut mysql = Console::new(Engine::MySql);
    mysql.set_server_version("8.0.36");
    assert_eq!(mysql.prompt(&shop), "mysql>");

    assert_eq!(ora().prompt(&PromptState::default()), "SQL>");
    assert_eq!(ora().continuation_prompt(&PromptState::default(), "DECLARE"), "  2");
    assert_eq!(ora().continuation_prompt(&PromptState::default(), "DECLARE\n  v NUMBER;"), "  3");
}

// -- Completeness ------------------------------------------------------------

#[test]
fn psql_runs_at_the_terminator_outside_quotes_and_parentheses() {
    let c = pg();
    assert_eq!(c.completeness("SELECT 1;"), Completeness::Complete);
    assert_eq!(c.completeness("SELECT 1"), Completeness::NeedMore);
    assert_eq!(c.completeness("SELECT ';'"), Completeness::NeedMore);
    assert_eq!(c.completeness("SELECT 'it''s';"), Completeness::Complete);
    assert_eq!(c.completeness("CREATE FUNCTION f() RETURNS int AS $$ SELECT 1; $$"), Completeness::NeedMore);
    assert_eq!(c.completeness("CREATE FUNCTION f() RETURNS int AS $$ SELECT 1; $$ LANGUAGE sql;"), Completeness::Complete);
    assert_eq!(c.completeness("SELECT 1 /* ; */"), Completeness::NeedMore);
    assert_eq!(c.completeness("SELECT 1 \\g"), Completeness::Complete);
    assert_eq!(c.completeness("\\dt"), Completeness::Complete);
    assert_eq!(c.completeness(""), Completeness::Complete);
    assert_eq!(c.completeness("-- note"), Completeness::Complete);
}

#[test]
fn mysql_runs_at_its_delimiter_or_backslash_g() {
    let mut c = my();
    assert_eq!(c.completeness("SELECT 1;"), Completeness::Complete);
    assert_eq!(c.completeness("SELECT 1\\G"), Completeness::Complete);
    assert_eq!(c.completeness("SELECT 'a;"), Completeness::NeedMore);
    assert_eq!(c.completeness("use shop"), Completeness::Complete);
    assert_eq!(c.completeness("source reports/monthly.sql"), Completeness::Complete);
    c.parse("delimiter //");
    assert_eq!(c.completeness("CREATE PROCEDURE p() BEGIN SELECT 1; END"), Completeness::NeedMore);
    assert_eq!(c.completeness("CREATE PROCEDURE p() BEGIN SELECT 1; END //"), Completeness::Complete);
    // A delimiter line changes how the rest of the same input splits.
    assert_eq!(my().completeness("delimiter $$\nSELECT 1;"), Completeness::NeedMore);
}

#[test]
fn sqlplus_runs_sql_at_a_final_semicolon_and_plsql_at_slash() {
    let c = ora();
    assert_eq!(c.completeness("SELECT * FROM dual;"), Completeness::Complete);
    assert_eq!(c.completeness("SELECT * FROM dual"), Completeness::NeedMore);
    assert_eq!(c.completeness("SELECT ';' FROM dual"), Completeness::NeedMore);
    assert_eq!(c.completeness("SELECT 1 FROM dual; -- done"), Completeness::Complete);
    assert_eq!(c.completeness("BEGIN\n  NULL;\nEND;"), Completeness::NeedMore);
    assert_eq!(c.completeness("BEGIN\n  NULL;\nEND;\n/"), Completeness::Complete);
    assert_eq!(c.completeness("CREATE OR REPLACE PROCEDURE p AS BEGIN NULL; END;"), Completeness::NeedMore);
    assert_eq!(c.completeness("SET SERVEROUTPUT ON"), Completeness::Complete);
    assert_eq!(c.completeness("DESC orders"), Completeness::Complete);
    assert_eq!(c.completeness("/"), Completeness::Complete);
    // A blank line ends a SQL statement into the buffer, unrun.
    assert_eq!(c.completeness("SELECT 1 FROM dual\n"), Completeness::Complete);
    assert_eq!(c.completeness("SELECT q'[;]' FROM dual"), Completeness::NeedMore);
}

// -- Parsing: psql ------------------------------------------------------------

#[test]
fn psql_statements_and_meta_commands() {
    let mut c = pg();
    assert_eq!(c.parse("SELECT 1; SELECT 2;"), vec![sql("SELECT 1"), sql("SELECT 2")]);
    assert_eq!(c.parse("\\dt nfs.*"), vec![Step::Meta(Meta::List { kind: ListKind::Tables, pattern: Some("nfs.*".into()), verbose: false })]);
    assert_eq!(c.parse("\\d+ orders"), vec![Step::Meta(Meta::Describe { name: "orders".into(), verbose: true })]);
    assert_eq!(c.parse("\\d"), vec![Step::Meta(Meta::List { kind: ListKind::Relations, pattern: None, verbose: false })]);
    assert_eq!(c.parse("\\x"), vec![Step::Output("Expanded display is on.".into())]);
    assert_eq!(c.settings.expanded, Expanded::On);
    assert_eq!(c.parse("\\timing on"), vec![Step::Output("Timing is on.".into())]);
    assert_eq!(c.parse("SELECT 1 \\gx"), vec![Step::Sql { text: "SELECT 1".into(), expanded: true, output: None }]);
    // \g on an empty buffer runs the last statement again.
    assert_eq!(c.parse("\\g"), vec![sql("SELECT 1")]);
    assert_eq!(c.parse("\\i setup.sql"), vec![Step::File(FileOp::Execute { path: "setup.sql".into(), relative: false })]);
    assert_eq!(c.parse("\\ir part.sql"), vec![Step::File(FileOp::Execute { path: "part.sql".into(), relative: true })]);
    assert_eq!(c.parse("\\q"), vec![Step::Quit]);
    assert_eq!(c.parse("\\lo_list"), vec![Step::Unsupported { command: "\\lo_list".into() }]);
}

#[test]
fn psql_variables_are_substituted() {
    let mut c = pg();
    assert!(c.parse("\\set id 42").is_empty());
    assert!(c.parse("\\set name O'Brien").is_empty());
    assert_eq!(c.parse("SELECT * FROM t WHERE id = :id AND n = :'name' AND x::text = ':id';"), vec![sql(
        "SELECT * FROM t WHERE id = 42 AND n = 'O''Brien' AND x::text = ':id'"
    )]);
    assert_eq!(c.parse("\\echo id is :id"), vec![Step::Output("id is 42".into())]);
    // Unset variables stay as typed.
    assert_eq!(c.parse("SELECT :nope;"), vec![sql("SELECT :nope")]);
}

#[test]
fn psql_keeps_the_buffer_across_a_meta_command() {
    let mut c = pg();
    assert_eq!(c.parse("SELECT 1 \\x"), vec![Step::Output("Expanded display is on.".into()), Step::Input("SELECT 1".into())]);
    assert_eq!(c.parse("SELECT 1"), vec![Step::Input("SELECT 1".into())]);
    assert_eq!(c.parse_script("SELECT 1;\nSELECT 2"), vec![sql("SELECT 1"), sql("SELECT 2")]);
}

#[test]
fn psql_refuses_programs_and_pipes() {
    let mut c = pg();
    assert!(matches!(&c.parse("\\! ls")[..], [Step::Refused { command, .. }] if command == "\\!"));
    match &c.parse("\\o |gzip > out.gz")[..] {
        [Step::Refused { why, instead, .. }] => {
            assert_eq!(why, "\\o | pipes output to a program, and this terminal never starts programs.");
            assert_eq!(instead, "To keep the output, write it to a file instead: \\o out.txt");
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(&c.parse("SELECT 1 \\g |cat")[..], [Step::Refused { .. }]));
    assert!(matches!(&c.parse("\\copy t to program 'gzip > x'")[..], [Step::Refused { .. }]));
    assert!(matches!(&c.parse("\\c otherdb")[..], [Step::Refused { .. }]));
    assert!(matches!(&c.parse("COPY t FROM STDIN;")[..], [Step::Refused { .. }]));
}

#[test]
fn prompt_commands_say_the_terminal_draws_its_own() {
    let own = |steps: Vec<Step>, name: &str| match &steps[..] {
        [Step::Unsupported { command }] => {
            assert_eq!(command, name);
            assert_eq!(unsupported_message(command), "Jnana's terminal uses its own prompt");
        }
        other => panic!("{name}: {other:?}"),
    };
    let mut c = pg();
    own(c.parse("\\set PROMPT1 '%n@%/%R%# '"), "\\set PROMPT1");
    own(c.parse("\\set PROMPT2 '> '"), "\\set PROMPT2");
    own(c.parse("\\set PROMPT3 '>> '"), "\\set PROMPT3");
    assert!(!c.vars.contains_key("PROMPT1"));
    // Any other variable is still set.
    assert!(c.parse("\\set cid 2").is_empty());
    assert_eq!(c.vars.get("cid").map(String::as_str), Some("2"));
    let mut c = Console::new(Engine::Oracle);
    own(c.parse("SET SQLPROMPT 'SQL> '"), "SET SQLPROMPT");
    own(c.parse("set sqlp x"), "SET SQLPROMPT");
    let mut c = my();
    own(c.parse("prompt \\u@\\h> "), "prompt");
    own(c.parse("\\R mysql> "), "prompt");
    // Other unsupported commands keep the general message.
    assert_eq!(unsupported_message("rehash"), "rehash isn't supported in Jnana's terminal yet");
}

#[test]
fn describe_of_a_missing_object_keeps_the_clients_wording() {
    // F16: these come back as errors (the block's error mark), worded as
    // each client prints them. mysql's DESCRIBE fails with the server's
    // own "ERROR 1146 (42S02): Table 'shop.nosuch' doesn't exist".
    assert_eq!(super::run::ora_not_found("orders"), "ERROR:\nORA-04043: object ORDERS does not exist");
    assert_eq!(super::run::pg_not_found("nosuch"), "Did not find any relation named \"nosuch\".");
}

#[test]
fn psql_autocommit_on_is_refused_as_writes_wait_for_commit() {
    let mut c = pg();
    // Off is what the terminal does anyway.
    for off in ["\\set AUTOCOMMIT off", "\\set AUTOCOMMIT 0", "\\set AUTOCOMMIT false"] {
        assert!(c.parse(off).is_empty(), "{off}");
    }
    match &c.parse("\\set AUTOCOMMIT on")[..] {
        [Step::Unsupported { command }] => {
            assert_eq!(command, "\\set AUTOCOMMIT on");
            assert_eq!(unsupported_message(command), super::AUTOCOMMIT_ON);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn psql_prints_notices_before_the_result() {
    let mut c = pg();
    // Every statement reads its notices (from memory, no round trip).
    assert_eq!(c.follow_up("SELECT 1"), vec![Meta::ServerOutput]);
    let notices = [
        crate::Notice { severity: "NOTICE", message: "hello from a notice".into(), detail: None, hint: None },
        crate::Notice { severity: "WARNING", message: "and a warning".into(), detail: Some("two\nlines".into()), hint: Some("the hint".into()) },
    ];
    let lines = super::run::notice_lines(&notices);
    assert_eq!(lines, ["NOTICE:  hello from a notice", "WARNING:  and a warning", "DETAIL:  two", "lines", "HINT:  the hint"]);
    // Shown whatever SERVEROUTPUT-like settings say; nothing when none.
    assert_eq!(c.server_output(lines).as_deref(), Some("NOTICE:  hello from a notice\nWARNING:  and a warning\nDETAIL:  two\nlines\nHINT:  the hint"));
    assert_eq!(c.server_output(Vec::new()), None);
    // MySQL reads none.
    assert!(!my().follow_up("SELECT 1").contains(&Meta::ServerOutput));
}

#[test]
fn psql_file_commands() {
    let mut c = pg();
    assert_eq!(c.parse("\\o out.txt"), vec![Step::File(FileOp::WriteOutput { path: Some("out.txt".into()), append: false })]);
    assert_eq!(c.parse("\\o"), vec![Step::File(FileOp::WriteOutput { path: None, append: false })]);
    let copy = c.parse("\\copy (SELECT * FROM nfs.nfs_settlement_batch WHERE batch_date = current_date - 1) TO 'out.csv' CSV HEADER");
    match &copy[..] {
        [Step::File(FileOp::WriteData { query, path, format })] => {
            assert_eq!(query, "SELECT * FROM nfs.nfs_settlement_batch WHERE batch_date = current_date - 1");
            assert_eq!(path.as_deref(), Some(std::path::Path::new("out.csv")));
            assert_eq!(format.kind, DataKind::Csv);
            assert_eq!(format.header, Header::Skip);
        }
        other => panic!("{other:?}"),
    }
    match &c.parse("\\copy orders (id, total) from 'in.tsv'")[..] {
        [Step::File(FileOp::ReadData { table, columns, format, .. })] => {
            assert_eq!(table, "orders");
            assert_eq!(columns, &["id", "total"]);
            assert_eq!(format.kind, DataKind::Text);
        }
        other => panic!("{other:?}"),
    }
    match &c.parse("\\copy orders to stdout with (format csv, delimiter ';')")[..] {
        [Step::File(FileOp::WriteData { query, path: None, format })] => {
            assert_eq!(query, "SELECT * FROM orders");
            assert_eq!(format.delimiter, ';');
        }
        other => panic!("{other:?}"),
    }
    c.parse("SELECT 1;");
    assert_eq!(c.parse("\\w q.sql"), vec![Step::File(FileOp::WriteStatement { path: "q.sql".into(), text: "SELECT 1".into(), append: false })]);
    assert_eq!(c.parse("\\e"), vec![Step::Edit { text: "SELECT 1".into() }]);
    assert_eq!(c.parse("\\e q.sql"), vec![Step::File(FileOp::LoadStatement { path: "q.sql".into() })]);
}

// -- Parsing: mysql -----------------------------------------------------------

#[test]
fn mysql_commands_and_statements() {
    let mut c = my();
    assert_eq!(c.parse("use shop;"), vec![sql("USE shop")]);
    assert_eq!(c.parse("SHOW TABLES;"), vec![sql("SHOW TABLES")]);
    assert_eq!(c.parse("SELECT * FROM orders WHERE id = 1042\\G"), vec![Step::Sql {
        text: "SELECT * FROM orders WHERE id = 1042".into(),
        expanded: true,
        output: None
    }]);
    assert_eq!(c.parse("source reports/monthly.sql"), vec![Step::File(FileOp::Execute { path: "reports/monthly.sql".into(), relative: false })]);
    assert_eq!(c.parse("\\. a.sql"), vec![Step::File(FileOp::Execute { path: "a.sql".into(), relative: false })]);
    assert_eq!(c.parse("status"), vec![Step::Meta(Meta::Status)]);
    assert_eq!(c.parse("warnings"), vec![Step::Output("Show warnings enabled.".into())]);
    assert_eq!(c.follow_up("SELECT 1"), vec![Meta::Warnings]);
    // What may return more than one result reads the rest first.
    assert_eq!(c.follow_up("CALL p()"), vec![Meta::MoreResults, Meta::Warnings]);
    assert_eq!(c.follow_up("select 1; select 2"), vec![Meta::MoreResults, Meta::Warnings]);
    assert!(c.parse("delimiter //").is_empty());
    assert_eq!(c.parse("CREATE PROCEDURE p() BEGIN SELECT 1; END //"), vec![sql("CREATE PROCEDURE p() BEGIN SELECT 1; END")]);
    // Several statements before another delimiter: one step, as the client
    // sends them; the session runs them in turn up to the first error.
    assert_eq!(c.parse("select 1 as a; select 2 as b //"), vec![sql("select 1 as a; select 2 as b")]);
    assert_eq!(super::my::statements("select 1 as a; select bad; select 2 as b"), ["select 1 as a", "select bad", "select 2 as b"]);
    assert_eq!(super::my::statements("select 1"), ["select 1"]);
    for whole in [
        "CREATE PROCEDURE p() BEGIN SELECT 1; END",
        "BEGIN NOT ATOMIC SELECT 1; SELECT 2; END",
        "IF 1 THEN SELECT 1; END IF",
        "l1: LOOP SELECT 1; LEAVE l1; END LOOP",
    ] {
        assert_eq!(super::my::statements(whole), [whole]);
    }
    assert_eq!(c.parse("BEGIN NOT ATOMIC SELECT 1; SELECT 2; END //"), vec![sql("BEGIN NOT ATOMIC SELECT 1; SELECT 2; END")]);
    assert_eq!(c.parse("IF 1 THEN SELECT 1; END IF //"), vec![sql("IF 1 THEN SELECT 1; END IF")]);
    assert!(matches!(&c.parse("system ls")[..], [Step::Refused { .. }]));
    assert!(matches!(&c.parse("\\! ls")[..], [Step::Refused { .. }]));
    assert!(matches!(&c.parse("pager less")[..], [Step::Refused { .. }]));
    assert!(matches!(&c.parse("connect other")[..], [Step::Refused { .. }]));
    assert_eq!(c.parse("rehash"), vec![Step::Unsupported { command: "rehash".into() }]);
    assert_eq!(c.parse("quit"), vec![Step::Quit]);
}

#[test]
fn mysql_tee_and_load_data_local() {
    let mut c = my();
    assert_eq!(c.parse("tee out.txt"), vec![
        Step::Output("Logging to file 'out.txt'".into()),
        Step::File(FileOp::WriteOutput { path: Some("out.txt".into()), append: true })
    ]);
    match &c.parse("LOAD DATA LOCAL INFILE 'orders.csv' INTO TABLE orders FIELDS TERMINATED BY ',' ENCLOSED BY '\"' IGNORE 1 LINES (id, total);")[..] {
        [Step::File(FileOp::ReadData { path, table, columns, format })] => {
            assert_eq!(path, std::path::Path::new("orders.csv"));
            assert_eq!(table, "orders");
            assert_eq!(columns, &["id", "total"]);
            assert_eq!(format.delimiter, ',');
            assert_eq!(format.quote, Some('"'));
            assert_eq!(format.skip, 1);
        }
        other => panic!("{other:?}"),
    }
    // Server-side LOAD DATA stays SQL.
    assert_eq!(c.parse("LOAD DATA INFILE '/tmp/x' INTO TABLE t;"), vec![sql("LOAD DATA INFILE '/tmp/x' INTO TABLE t")]);
}

// -- Parsing: SQL*Plus ---------------------------------------------------------

/// The query tab asks this before it sends a statement.
#[test]
fn a_sqlplus_command_is_recognised_and_sql_is_not() {
    use super::sqlplus_command;
    for (text, command) in [
        ("set serveroutput on", "SET"),
        ("-- setup\n/* x */ SET SERVEROUTPUT ON\nSELECT 1 FROM dual", "SET"),
        ("exec p(1)", "EXECUTE"),
        ("desc emp;", "DESCRIBE"),
        ("show errors", "SHOW"),
        ("col name format a20", "COLUMN"),
        ("@script.sql", "@"),
        ("!ls", "HOST"),
    ] {
        assert_eq!(sqlplus_command(text), Some(command), "{text}");
    }
    for sql in [
        "SELECT 1 FROM dual",
        "set transaction read only",
        "SET ROLE admin",
        "SET CONSTRAINTS ALL DEFERRED",
        "commit",
        "savepoint a",
        "delete from t",
        "insert into t values (1)",
        "BEGIN NULL; END;",
        "CALL p()",
        "rename a to b",
        "revoke select on t from u",
        "",
    ] {
        assert_eq!(sqlplus_command(sql), None, "{sql}");
    }
}

#[test]
fn sqlplus_buffer_slash_and_plsql() {
    let mut c = ora();
    assert_eq!(c.parse("SELECT * FROM dual;"), vec![sql("SELECT * FROM dual")]);
    assert_eq!(c.parse("/"), vec![sql("SELECT * FROM dual")]);
    let block = "DECLARE\n  v_open NUMBER;\nBEGIN\n  NULL;\nEND;\n/";
    assert_eq!(c.parse(block), vec![sql("DECLARE\n  v_open NUMBER;\nBEGIN\n  NULL;\nEND;")]);
    assert_eq!(c.follow_up("BEGIN NULL; END;"), vec![Meta::ServerOutput, Meta::MoreResults]);
    // A blank line keeps the statement in the buffer; `/` runs it.
    assert!(c.parse("SELECT 2 FROM dual\n").is_empty());
    assert_eq!(c.parse("/"), vec![sql("SELECT 2 FROM dual")]);
    assert_eq!(ora().parse("/"), vec![Step::Error("SP2-0103: Nothing in SQL buffer to run.".into())]);
}

/// The SQL steps of `input` on a fresh SQL*Plus console.
fn ora_sql(input: &str) -> Vec<String> {
    ora()
        .parse(input)
        .into_iter()
        .filter_map(|s| match s {
            Step::Sql { text, .. } => Some(text),
            _ => None,
        })
        .collect()
}

#[test]
fn sqlplus_splits_statements_on_one_line() {
    // The acceptance repro: one line, four statements, each sent alone.
    let line = "INSERT INTO jnana_accept VALUES (1, 'one'); INSERT INTO jnana_accept VALUES (2, 'two'); INSERT INTO jnana_accept VALUES (3, 'three'); COMMIT;";
    assert_eq!(
        ora_sql(line),
        [
            "INSERT INTO jnana_accept VALUES (1, 'one')",
            "INSERT INTO jnana_accept VALUES (2, 'two')",
            "INSERT INTO jnana_accept VALUES (3, 'three')",
            "COMMIT"
        ]
    );
    assert_eq!(ora().completeness(line), Completeness::Complete);
    // Unterminated SQL after the last `;` waits for more; a comment does not.
    assert_eq!(ora().completeness("SELECT 1 FROM dual; SELECT 2"), Completeness::NeedMore);
    assert_eq!(ora().completeness("SELECT 1 FROM dual; SELECT 2 FROM dual; -- x; y"), Completeness::Complete);
    let s = ora::scan("SELECT 1 FROM dual; SELECT 2\nFROM dual;");
    assert_eq!(
        s.units,
        [
            Unit::Sql { text: "SELECT 1 FROM dual".into(), end: End::Semicolon },
            Unit::Sql { text: "SELECT 2\nFROM dual".into(), end: End::Semicolon }
        ]
    );
    // An empty statement between two `;` is nothing.
    assert_eq!(ora_sql("SELECT 1 FROM dual;; SELECT 2 FROM dual;"), ["SELECT 1 FROM dual", "SELECT 2 FROM dual"]);
}

#[test]
fn sqlplus_keeps_semicolons_of_blocks_strings_comments_and_commands() {
    // PL/SQL: one block, its inner `;` kept, run at `/`.
    assert_eq!(ora_sql("BEGIN x := 1; y := 2; END;\n/"), ["BEGIN x := 1; y := 2; END;"]);
    assert_eq!(
        ora_sql("DECLARE n NUMBER; BEGIN n := 1; dbms_output.put_line('a;b'); END;\n/"),
        ["DECLARE n NUMBER; BEGIN n := 1; dbms_output.put_line('a;b'); END;"]
    );
    assert_eq!(ora_sql("CREATE OR REPLACE PROCEDURE p AS BEGIN NULL; END;\n/"), ["CREATE OR REPLACE PROCEDURE p AS BEGIN NULL; END;"]);
    // A statement, then a block on the same line: the block waits for `/`.
    let s = ora::scan("SELECT 1 FROM dual; BEGIN NULL; END;");
    assert_eq!(s.units, [Unit::Sql { text: "SELECT 1 FROM dual".into(), end: End::Semicolon }]);
    assert_eq!((s.rest.as_str(), s.open), ("BEGIN NULL; END;", scan::Open::Block));
    // Strings, q-quotes, quoted identifiers and comments.
    assert_eq!(ora_sql("SELECT 'a; b' FROM dual; SELECT 2 FROM dual;"), ["SELECT 'a; b' FROM dual", "SELECT 2 FROM dual"]);
    assert_eq!(ora_sql("SELECT q'[a; b]' FROM dual; SELECT q'{c;}' FROM dual;"), ["SELECT q'[a; b]' FROM dual", "SELECT q'{c;}' FROM dual"]);
    assert_eq!(ora_sql("SELECT 1 AS \"a;b\" FROM dual;"), ["SELECT 1 AS \"a;b\" FROM dual"]);
    assert_eq!(ora_sql("SELECT 1 FROM dual; -- then; more"), ["SELECT 1 FROM dual"]);
    assert_eq!(ora_sql("SELECT 1 /* a; b */ FROM dual;"), ["SELECT 1 /* a; b */ FROM dual"]);
    assert_eq!(ora_sql("SELECT 1 FROM dual;\nSELECT 2 FROM dual;"), ["SELECT 1 FROM dual", "SELECT 2 FROM dual"]);
    // SQL*Plus command lines own their `;`.
    assert_eq!(ora().parse("PROMPT one; two"), vec![Step::Output("one; two".into())]);
    assert_eq!(ora_sql("EXEC p1; p2"), ["BEGIN p1; p2; END;"]);
}

#[test]
fn sqlplus_commands_with_abbreviations() {
    let mut c = ora();
    assert!(c.parse("SET SERVEROUTPUT ON").is_empty());
    assert!(c.settings.serveroutput);
    assert!(c.parse("set lines 200 pages 50").is_empty());
    assert_eq!((c.settings.linesize, c.settings.pagesize), (200, 50));
    assert_eq!(c.parse("DESC nfs_settlement_batch"), vec![Step::Meta(Meta::Describe { name: "nfs_settlement_batch".into(), verbose: false })]);
    assert_eq!(c.parse("EXEC dbms_stats.gather_table_stats(USER, 'T')"), vec![sql("BEGIN dbms_stats.gather_table_stats(USER, 'T'); END;")]);
    assert_eq!(c.parse("PROMPT Loading…"), vec![Step::Output("Loading…".into())]);
    assert_eq!(c.parse("@monthly"), vec![Step::File(FileOp::Execute { path: "monthly.sql".into(), relative: false })]);
    assert_eq!(c.parse("@@part.sql"), vec![Step::File(FileOp::Execute { path: "part.sql".into(), relative: true })]);
    assert_eq!(c.parse("SHOW USER"), vec![Step::Meta(Meta::ShowUser)]);
    assert_eq!(c.parse("sho lin"), vec![Step::Output("linesize 200".into())]);
    assert_eq!(c.parse("SPOOL out"), vec![Step::File(FileOp::WriteOutput { path: Some("out.lst".into()), append: false })]);
    assert_eq!(c.parse("SPOOL OFF"), vec![Step::File(FileOp::WriteOutput { path: None, append: false })]);
    assert_eq!(c.parse("SET TRANSACTION READ ONLY;"), vec![sql("SET TRANSACTION READ ONLY")]);
    assert_eq!(c.parse("exit"), vec![Step::Quit]);
    assert_eq!(c.parse("TTITLE 'x'"), vec![Step::Unsupported { command: "TTITLE".into() }]);
    assert_eq!(c.parse("SET ECHO ON"), vec![Step::Unsupported { command: "SET ECHO".into() }]);
}

#[test]
fn sqlplus_refuses_hosts_and_instance_commands() {
    let mut c = ora();
    for cmd in ["HOST ls", "!ls", "$dir", "STARTUP", "SHUTDOWN IMMEDIATE", "RECOVER DATABASE", "ARCHIVE LOG LIST", "COPY FROM a TO b", "CONNECT scott/tiger"] {
        assert!(matches!(&c.parse(cmd)[..], [Step::Refused { .. }]), "{cmd}");
    }
}

#[test]
fn sqlplus_substitution_and_verify() {
    let mut c = ora();
    assert!(c.parse("DEFINE id = 42").is_empty());
    assert_eq!(c.parse("SELECT * FROM t WHERE id = &id;"), vec![
        Step::Output("old   1: SELECT * FROM t WHERE id = &id\nnew   1: SELECT * FROM t WHERE id = 42".into()),
        sql("SELECT * FROM t WHERE id = 42"),
    ]);
    assert!(matches!(&c.parse("SELECT &nope FROM dual;")[..], [Step::Error(_)]));
    c.parse("SET DEFINE OFF");
    assert_eq!(c.parse("SELECT 'A&B' FROM dual;"), vec![sql("SELECT 'A&B' FROM dual")]);
}

#[test]
fn sqlplus_bind_variables_round_trip_through_dbms_output() {
    let mut c = ora();
    assert!(c.parse("VARIABLE n NUMBER").is_empty());
    let steps = c.parse("EXEC :n := 5");
    let [Step::Sql { text, .. }] = &steps[..] else { panic!("{steps:?}") };
    assert!(text.starts_with("DECLARE\n  \"B_N\" NUMBER := NULL;\nBEGIN\nBEGIN \"B_N\" := 5; END;"), "{text}");
    assert_eq!(c.follow_up(text), vec![Meta::ServerOutput, Meta::MoreResults]);
    assert_eq!(c.server_output(vec!["\u{1}N\u{2}5".into()]), None);
    assert_eq!(c.parse("PRINT n"), vec![Step::Output("         N\n----------\n         5".into())]);
    assert_eq!(c.parse("SELECT :n FROM dual;"), vec![sql("SELECT 5 FROM dual")]);
}

#[test]
fn sqlplus_whenever_sqlerror() {
    let mut c = ora();
    c.parse("WHENEVER SQLERROR EXIT ROLLBACK");
    let failed = StatementResult {
        sql: "x".into(),
        outcome: Outcome::Error("ORA-00942".into()),
        elapsed: Duration::ZERO,
        error_kind: None,
        note: None,
        kind: crate::engine::StatementKind::Read,
        warnings: 0,
        sent: None,
    };
    assert_eq!(c.observe(&failed, false), OnError::Stop { then: Some(EndTxn::Rollback) });
    c.parse("WHENEVER SQLERROR CONTINUE");
    assert_eq!(c.observe(&failed, false), OnError::Continue);
    // Decision 15: EXIT never commits, even EXIT COMMIT; the ROLLBACK the
    // terminal sends then says the input stopped.
    for clause in ["EXIT", "EXIT COMMIT", "EXIT SQL.SQLCODE COMMIT"] {
        c.parse(&format!("WHENEVER SQLERROR {clause}"));
        assert_eq!(c.observe(&failed, false), OnError::Stop { then: Some(EndTxn::Rollback) }, "{clause}");
        let rollback = ok("ROLLBACK");
        c.observe(&rollback, false);
        assert_eq!(c.format(&rollback, false), EXIT_ROLLED_BACK);
        // Only that one: a later ROLLBACK reads as usual.
        c.observe(&rollback, false);
        assert_eq!(c.format(&rollback, false), "\nRollback complete.");
    }
    // What wasn't sent ends the input whatever the setting, with nothing
    // sent after it, and a later ROLLBACK isn't taken for Jnana's.
    let unsent = StatementResult { error_kind: Some(crate::ErrorKind::Refused), ..failed };
    assert_eq!(c.observe(&unsent, false), OnError::Stop { then: None });
    c.parse("WHENEVER SQLERROR CONTINUE");
    assert_eq!(c.observe(&unsent, false), OnError::Stop { then: None });
    let rollback = ok("ROLLBACK");
    c.observe(&rollback, false);
    assert_eq!(c.format(&rollback, false), "\nRollback complete.");
}

fn ok(sql: &str) -> StatementResult {
    StatementResult {
        sql: sql.into(),
        outcome: Outcome::Affected(1),
        elapsed: Duration::ZERO,
        error_kind: None,
        note: None,
        kind: crate::engine::StatementKind::Write,
        warnings: 0,
        sent: None,
    }
}

#[test]
fn substitution_says_what_ran() {
    // psql: `:var`s.
    let mut c = pg();
    c.parse("\\set cid 2");
    assert_eq!(c.parse("UPDATE t SET n = 1 WHERE id = :cid;"), vec![sql("UPDATE t SET n = 1 WHERE id = 2")]);
    let r = ok("UPDATE t SET n = 1 WHERE id = 2");
    c.observe(&r, false);
    assert_eq!(c.format(&r, false), "Ran as: UPDATE t SET n = 1 WHERE id = 2\nUPDATE 1");
    // Typed without a variable: no line.
    c.parse("UPDATE t SET n = 1 WHERE id = 2;");
    c.observe(&r, false);
    assert_eq!(c.format(&r, false), "UPDATE 1");

    // SQL*Plus with VERIFY OFF (Jnana's default): "Ran as" instead of old/new.
    let mut c = ora();
    c.parse("SET VERIFY OFF");
    c.parse("DEFINE cid = 2");
    assert_eq!(c.parse("UPDATE t SET n = 1 WHERE id = &cid;"), vec![sql("UPDATE t SET n = 1 WHERE id = 2")]);
    let r = ok("UPDATE t SET n = 1 WHERE id = 2");
    c.observe(&r, false);
    assert!(c.format(&r, false).starts_with("Ran as: UPDATE t SET n = 1 WHERE id = 2\n"), "{}", c.format(&r, false));
}

#[test]
fn a_bind_variable_block_keeps_what_was_typed() {
    let mut c = ora();
    c.parse("VARIABLE n NUMBER");
    let steps = c.parse("exec :n := 41 + 1");
    let [Step::Sql { text, .. }] = &steps[..] else { panic!("{steps:?}") };
    assert!(text.starts_with("DECLARE"), "{text}");
    assert_eq!(c.typed_for(text), Some("exec :n := 41 + 1"));
    assert_eq!(c.typed_for("SELECT 1 FROM dual"), None);
    // Once its result is in, it is forgotten.
    c.observe(&ok(text), false);
    assert_eq!(c.typed_for(text), None);
}

#[test]
fn a_unit_created_with_compilation_errors_says_so() {
    let sql = "CREATE OR REPLACE PROCEDURE jnana_bad AS BEGIN nope; END;";
    let warning = format::compiled_with_errors(sql).expect("a unit");
    assert_eq!(warning, "Warning: Procedure created with compilation errors.");
    assert_eq!(format::compiled_with_errors("CREATE PACKAGE BODY p AS END;").as_deref(), Some("Warning: Package body created with compilation errors."));
    assert_eq!(format::compiled_with_errors("CREATE TABLE t (id NUMBER)"), None);
    // The note replaces "Procedure created." (the terminal shows the note).
    let c = ora();
    let mut r = ok(sql);
    r.outcome = Outcome::Affected(0);
    assert_eq!(c.format(&r, false), "\nProcedure created.");
    r.note = Some(warning);
    assert_eq!(c.format(&r, false), "");
}

#[test]
fn sqlplus_prints_timestamps_in_the_session_formats() {
    let mut c = Console::new_with(Engine::Oracle, &ConsoleDefaults::jnana(Engine::Oracle));
    let rs = crate::ResultSet {
        columns: vec![
            crate::Column::new("CREATED_AT", "TIMESTAMP"),
            crate::Column::new("NOW", "TIMESTAMP WITH TIME ZONE"),
            crate::Column::new("D", "DATE"),
        ],
        cells: vec![Some("2026-12-04 15:43:23.368983".into()), Some("2026-12-04 18:31:49.407978".into()), Some("2026-12-04 09:00:00".into())],
        truncated: false,
    };
    let r = StatementResult { outcome: Outcome::Rows(rs), ..ok("SELECT created_at, systimestamp now, sysdate d FROM t") };
    let out = c.format(&r, false);
    // The default FF prints the column's fractional digits, as SQL*Plus
    // does (TIMESTAMP(6) here; the old default was FF3).
    assert!(out.contains("2026-12-04 15:43:23.368983"), "{out}");
    assert!(out.contains("2026-12-04 18:31:49.407978 +00:00"), "{out}");
    assert!(out.contains("2026-12-04 09:00:00"), "{out}");
    // A typed ALTER SESSION changes what follows.
    c.observe(&ok("ALTER SESSION SET NLS_TIMESTAMP_FORMAT = 'DD-MON-RR HH.MI.SSXFF AM'"), false);
    c.observe(&ok("alter session set nls_timestamp_tz_format = 'HH24:MI TZR'"), false);
    let out = c.format(&r, false);
    assert!(out.contains("04-DEC-26 03.43.23.368983 PM"), "{out}");
    assert!(out.contains("18:31 +00:00"), "{out}");
}

#[test]
fn only_psql_writes_output_files_without_the_prompt() {
    assert!(!pg().spool_echoes());
    assert!(my().spool_echoes());
    assert!(ora().spool_echoes());
}

#[test]
fn psql_marks_a_failed_transaction() {
    let mut c = pg();
    let r = |sql: &str, ok: bool| StatementResult {
        sql: sql.into(),
        outcome: if ok { Outcome::Affected(0) } else { Outcome::Error("ERROR 42703: x".into()) },
        elapsed: Duration::ZERO,
        error_kind: None,
        note: None,
        kind: crate::engine::StatementKind::Write,
        warnings: 0,
        sent: None,
    };
    c.observe(&r("UPDATE t SET x = 1", false), true);
    assert!(c.txn_failed());
    c.observe(&r("ROLLBACK", true), false);
    assert!(!c.txn_failed());
}

// -- Data files ----------------------------------------------------------------

#[test]
fn csv_and_text_records() {
    let csv = DataFormat { header: Header::Skip, ..DataFormat::csv() };
    let rows = parse_records("id,name\n1,\"a, b\"\n2,\n3,\"\"\n", &csv);
    assert_eq!(rows, vec![
        vec![Some("1".into()), Some("a, b".into())],
        vec![Some("2".into()), None],
        vec![Some("3".into()), Some("".into())],
    ]);
    let text = DataFormat::text();
    assert_eq!(parse_records("1\t\\N\tx\\ty\n", &text), vec![vec![Some("1".into()), None, Some("x\ty".into())]]);
    let out = write_records(&["id".into(), "name".into()], &rows, &csv);
    assert_eq!(out, "id,name\n1,\"a, b\"\n2,\n3,\"\"\n");
}

// -- Cut forms ------------------------------------------------------------------

fn one_value(value: &str) -> StatementResult {
    let rows = crate::ResultSet { columns: vec![crate::Column::new("doc", "text")], cells: vec![Some(value.into())], truncated: false };
    StatementResult { outcome: Outcome::Rows(rows), ..ok("SELECT doc FROM d") }
}

#[test]
fn the_cut_form_takes_the_shape_the_whole_values_get() {
    // Too wide only on its sixth line, which the cut form leaves out.
    let result = one_value(&format!("a\nb\nc\nd\ne\n{}", "x".repeat(200)));
    let mut psql = pg();
    psql.settings.expanded = Expanded::Auto;
    psql.settings.width = Some(80);
    let mut mysql = my();
    mysql.settings.auto_vertical = true;
    mysql.settings.width = Some(80);
    for (console, vertical) in [(psql, "RECORD 1"), (mysql, "1. row")] {
        assert!(console.format(&result, false).contains(vertical), "the whole print is vertical");
        let (cut, first) = console.format_drawn(&result, false).expect("a value to cut");
        let text: Vec<&str> = cut.iter().map(|l| l.text.as_str()).collect();
        assert!(text.iter().any(|l| l.contains(vertical)), "so is the cut one: {text:?}");
        assert!(text[first].contains('…'), "{first}: {text:?}");
    }
}

#[test]
fn the_dots_of_a_cut_never_turn_the_cut_form_vertical() {
    // Its fifth line is its widest: cut, that line is one column wider.
    let result = one_value(&format!("a\nb\nc\nd\n{}\nz", "x".repeat(70)));
    let mut tables = 0;
    for width in 60..100 {
        let mut psql = pg();
        psql.settings.expanded = Expanded::Auto;
        psql.settings.width = Some(width);
        let mut mysql = my();
        mysql.settings.auto_vertical = true;
        mysql.settings.width = Some(width);
        for (console, vertical) in [(psql, "RECORD 1"), (mysql, "1. row")] {
            let (cut, _) = console.format_drawn(&result, false).expect("a value to cut");
            let whole = console.format(&result, false).contains(vertical);
            assert_eq!(cut.iter().any(|l| l.text.contains(vertical)), whole, "at width {width}");
            tables += usize::from(!whole);
        }
    }
    assert!(tables > 0, "some widths print a table");
}

#[test]
fn a_cut_value_that_ends_in_dots_is_still_said_to_be_cut() {
    let (cut, first) = pg().format_drawn(&one_value(&format!("{}…", "x".repeat(600))), false).expect("cut");
    assert!(cut[first].text.ends_with('…') && cut[first].text.chars().count() < 510, "{}", cut[first].text);
    // Short, it is drawn as it is; so is a tab, swapped where it is drawn.
    assert!(pg().format_drawn(&one_value("soon…"), false).is_none());
    assert!(pg().format_drawn(&one_value("a\tb"), false).is_none());
}
