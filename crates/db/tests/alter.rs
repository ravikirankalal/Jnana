//! Schema changes without a server: each engine's statements, their order,
//! quoting, a draft put on a changed table, and the saved form.
//!
//! Not here: what the servers do with them (`alter_live.rs`).

use jnana_db::{
    Change, CheckWhat, ConflictWhy, Dependent, DependentKind, Draft, DraftLine, Effect, Engine, ForeignRef, Identity, KeyColumn,
    KeyKind, LineId, LineState, Locked, NewKey, Offer, OnDelete, ProblemWhat, RebaseNote, Rights, SchemaColumn, SchemaKey,
    TableSchema,
};

const ENGINES: [Engine; 3] = [Engine::Postgres, Engine::MySql, Engine::Oracle];

/// The engine's spelling of a name in these tests.
fn n(engine: Engine, name: &str) -> String {
    if engine == Engine::Oracle { name.to_ascii_uppercase() } else { name.to_string() }
}

fn column(engine: Engine, name: &str, type_sql: &str, nullable: bool) -> SchemaColumn {
    SchemaColumn { name: n(engine, name), type_sql: type_sql.into(), nullable, ..Default::default() }
}

fn types(engine: Engine) -> (&'static str, &'static str, &'static str) {
    match engine {
        Engine::Postgres => ("bigint", "text", "character varying(100)"),
        Engine::MySql => ("bigint", "varchar(200)", "varchar(100)"),
        Engine::Oracle => ("NUMBER(19)", "VARCHAR2(200)", "VARCHAR2(100)"),
    }
}

/// `orders(id, customer_id, status, note)` with a primary key and an index on
/// `status`.
fn orders(engine: Engine) -> TableSchema {
    let (whole, text, _) = types(engine);
    let identity = if engine == Engine::MySql { Identity::AutoIncrement } else { Identity::ByDefault };
    let key_column = |name: &str| KeyColumn { name: n(engine, name), descending: false };
    TableSchema {
        engine,
        version: match engine {
            Engine::Postgres => "17.2",
            Engine::MySql => "8.4.0",
            Engine::Oracle => "Oracle 23.4.0.0.0",
        }
        .into(),
        schema: match engine {
            Engine::Postgres => "public",
            Engine::MySql => "shop",
            Engine::Oracle => "JNANA",
        }
        .into(),
        name: n(engine, "orders"),
        comment: None,
        columns: vec![
            SchemaColumn { identity: Some(identity), ..column(engine, "id", whole, false) },
            column(engine, "customer_id", whole, false),
            SchemaColumn { default: Some("'new'".into()), ..column(engine, "status", text, false) },
            column(engine, "note", text, true),
        ],
        keys: vec![
            SchemaKey {
                name: if engine == Engine::MySql { "PRIMARY".into() } else { n(engine, "orders_pkey") },
                kind: KeyKind::Primary,
                columns: vec![key_column("id")],
                drop_only: None,
            },
            SchemaKey {
                name: n(engine, "orders_status_idx"),
                kind: KeyKind::Index { unique: false, method: None },
                columns: vec![key_column("status")],
                drop_only: None,
            },
        ],
        row_estimate: Some(48_200),
        size_bytes: Some(2_000_000_000),
        own_types: Vec::new(),
        rights: Rights::Allowed,
        backslash_escapes: engine == Engine::MySql,
        limits: Default::default(),
    }
}

fn id_of(d: &Draft, name: &str) -> LineId {
    d.columns().iter().find(|c| c.value.name.eq_ignore_ascii_case(name)).expect("the column").id
}

fn sql(d: &Draft) -> Vec<String> {
    d.plan().expect("a plan").steps.into_iter().map(|s| s.sql).collect()
}

/// Rename a column, shorten another, drop a third.
fn mixed(engine: Engine) -> Draft {
    let mut d = Draft::of(orders(engine));
    let (status, note, customer) = (id_of(&d, "status"), id_of(&d, "note"), id_of(&d, "customer_id"));
    d.set_column_name(status, &n(engine, "state"));
    d.set_column_type(note, types(engine).2);
    d.drop_column(customer);
    d
}

#[test]
fn rename_type_change_and_drop_on_each_engine() {
    assert_eq!(
        sql(&mixed(Engine::Postgres)),
        [
            "ALTER TABLE public.orders RENAME COLUMN status TO state",
            "ALTER TABLE public.orders\n  ALTER COLUMN note TYPE character varying(100)",
            "ALTER TABLE public.orders\n  DROP COLUMN customer_id",
        ]
    );
    assert_eq!(
        sql(&mixed(Engine::MySql)),
        [
            "ALTER TABLE shop.orders\n  RENAME COLUMN status TO state,\n  MODIFY COLUMN note varchar(100) NULL",
            "ALTER TABLE shop.orders\n  DROP COLUMN customer_id",
        ]
    );
    assert_eq!(
        sql(&mixed(Engine::Oracle)),
        [
            "ALTER TABLE JNANA.ORDERS RENAME COLUMN STATUS TO STATE",
            "ALTER TABLE JNANA.ORDERS\n  MODIFY (\n    NOTE VARCHAR2(100)\n  )",
            "ALTER TABLE JNANA.ORDERS DROP (CUSTOMER_ID)",
        ]
    );
}

#[test]
fn what_is_copied_is_what_runs_lock_limit_included() {
    let pg = mixed(Engine::Postgres).plan().unwrap();
    assert_eq!(pg.before, ["BEGIN", "SET LOCAL lock_timeout = '10s'"]);
    assert_eq!(pg.after, ["COMMIT"]);
    assert!(pg.all_or_nothing);
    assert!(pg.script().starts_with("BEGIN;\nSET LOCAL lock_timeout = '10s';\nALTER TABLE"));
    assert!(pg.script().ends_with("DROP COLUMN customer_id;\nCOMMIT;"));

    let my = mixed(Engine::MySql).plan().unwrap();
    // Strict mode, so that a value that doesn't fit refuses the change.
    assert_eq!(
        my.before,
        [
            "SET @jnana_lock_wait = @@SESSION.lock_wait_timeout, @jnana_sql_mode = @@SESSION.sql_mode",
            "SET SESSION lock_wait_timeout = 10",
            "SET SESSION sql_mode = CONCAT_WS(',', NULLIF(@@SESSION.sql_mode, ''), 'STRICT_ALL_TABLES')",
        ]
    );
    assert_eq!(my.after, ["SET SESSION sql_mode = @jnana_sql_mode", "SET SESSION lock_wait_timeout = @jnana_lock_wait"]);
    assert!(!my.all_or_nothing);

    let ora = mixed(Engine::Oracle).plan().unwrap();
    assert_eq!(ora.before, ["ALTER SESSION SET DDL_LOCK_TIMEOUT = 10"]);
    assert!(ora.after.is_empty(), "the session ends instead");
}

#[test]
fn a_dropped_column_says_what_it_deletes() {
    for engine in ENGINES {
        let plan = mixed(engine).plan().unwrap();
        assert!(plan.deletes_values());
        let last = plan.steps.last().unwrap();
        let mut said = vec![Effect::DeletesValues { column: n(engine, "customer_id"), rows: Some(48_200) }];
        if engine == Engine::Oracle {
            said.push(Effect::CopiesTable { size_bytes: Some(2_000_000_000), writes_wait: true });
        }
        assert_eq!(last.effects, said);
        assert_eq!(last.changes, [Change::DropColumn { column: n(engine, "customer_id") }]);
    }
}

#[test]
fn an_unchanged_draft_sends_nothing() {
    for engine in ENGINES {
        let mut d = Draft::of(orders(engine));
        assert!(d.is_unchanged());
        assert!(d.plan().unwrap().script().is_empty());
        // A change taken back is no change.
        let status = id_of(&d, "status");
        d.set_column_name(status, "something");
        assert_eq!(d.line_state(DraftLine::Column(status)), LineState::Changed);
        d.take_back(DraftLine::Column(status));
        assert!(d.is_unchanged());
    }
}

#[test]
fn keys_go_first_new_ones_alone_and_deletions_last() {
    let engine = Engine::Postgres;
    let mut d = Draft::of(orders(engine));
    let index = d.keys()[1].id;
    d.drop_key(index);
    let customer = id_of(&d, "customer_id");
    let target = ForeignRef {
        schema: "public".into(),
        table: "customers".into(),
        columns: vec!["id".into()],
        on_delete: OnDelete::Cascade,
        on_update: OnDelete::NoAction,
    };
    d.set_points_to(customer, Some(target));
    let check = d.add_key(NewKey::Check);
    d.set_check(check, "id > 0");
    let note = id_of(&d, "note");
    d.drop_column(note);
    assert_eq!(
        sql(&d),
        [
            "DROP INDEX public.orders_status_idx",
            "ALTER TABLE public.orders ADD CONSTRAINT orders_check CHECK (id > 0)",
            "ALTER TABLE public.orders ADD CONSTRAINT orders_customer_id_fkey FOREIGN KEY (customer_id) \
             REFERENCES public.customers (id) ON DELETE CASCADE",
            "ALTER TABLE public.orders\n  DROP COLUMN note",
        ]
    );
}

#[test]
fn a_dropped_column_takes_its_index_along_and_gives_it_back() {
    let mut d = Draft::of(orders(Engine::Postgres));
    let status = id_of(&d, "status");
    d.drop_column(status);
    assert_eq!(d.line_state(DraftLine::Key(d.keys()[1].id)), LineState::Dropped);
    assert_eq!(sql(&d), ["DROP INDEX public.orders_status_idx", "ALTER TABLE public.orders\n  DROP COLUMN status"]);
    d.take_back(DraftLine::Column(status));
    assert!(d.is_unchanged());

    // MySQL drops the index with the column; the step says so.
    let mut d = Draft::of(orders(Engine::MySql));
    let status = id_of(&d, "status");
    d.drop_column(status);
    let plan = d.plan().unwrap();
    assert_eq!(plan.steps.len(), 1);
    assert!(plan.steps[0].changes.iter().any(|c| matches!(c, Change::DropKey { name, .. } if name == "orders_status_idx")));
}

#[test]
fn a_column_dropped_and_kept_again_leaves_the_draft_as_it_was() {
    for engine in ENGINES {
        let mut d = Draft::of(orders(engine));
        let (customer, note) = (id_of(&d, "customer_id"), id_of(&d, "note"));
        let both = d.add_key(NewKey::Index);
        d.set_key_columns(both, &[(note, false), (customer, true)]);
        let alone = d.add_key(NewKey::Unique);
        d.set_key_columns(alone, &[(note, false)]);
        let foreign = d.add_key(NewKey::Foreign(ForeignRef {
            schema: orders(engine).schema,
            table: n(engine, "people"),
            columns: vec![n(engine, "a"), n(engine, "b")],
            on_delete: OnDelete::Cascade,
            on_update: OnDelete::NoAction,
        }));
        d.set_key_columns(foreign, &[(customer, false), (note, false)]);
        // The server's primary key, changed to take the column too.
        d.set_primary(note, true);
        d.set_column_name(note, &n(engine, "remark"));
        let before = d.clone();
        let names: Vec<String> = [both, alone, foreign].iter().map(|k| d.key_name(*k)).collect();

        d.drop_column(note);
        // Nothing is made without the column: each says so, and no plan.
        assert_eq!(d.key(both).unwrap().value.columns.len(), 2, "{engine:?}");
        assert_eq!(d.key(alone).unwrap().value.columns.len(), 1);
        let problems = d.plan().unwrap_err();
        let dropped = ProblemWhat::ColumnDropped { column: n(engine, "note") };
        for key in [both, alone, foreign, d.keys()[0].id] {
            assert!(problems.iter().any(|p| p.line == DraftLine::Key(key) && p.what == dropped), "{engine:?}: {problems:?}");
        }
        // It is kept over a restart as it is.
        let mut read = Draft::from_saved(&d.to_saved()).expect("the draft");
        assert_eq!(read, d);

        read.take_back(DraftLine::Column(note));
        assert_eq!(read, before, "{engine:?}");
        assert_eq!([both, alone, foreign].iter().map(|k| read.key_name(*k)).collect::<Vec<_>>(), names);
    }
}

#[test]
fn what_is_changed_after_a_drop_stays_the_users() {
    let mut d = Draft::of(orders(Engine::Postgres));
    let (customer, status, note) = (id_of(&d, "customer_id"), id_of(&d, "status"), id_of(&d, "note"));
    let index = d.add_key(NewKey::Index);
    d.set_key_columns(index, &[(note, false), (customer, false)]);
    d.drop_column(note);
    // The user takes the column out of the index: now it can be made.
    d.set_key_columns(index, &[(customer, false)]);
    d.set_column_type(status, "character varying(20)");
    assert!(d.plan().is_ok());
    d.take_back(DraftLine::Column(note));
    assert_eq!(d.key(index).unwrap().value.columns.len(), 1);
    assert_eq!(d.column(status).unwrap().value.type_sql, "character varying(20)");

    // A server's index over two dropped columns comes back with the second.
    let mut base = orders(Engine::Postgres);
    base.keys[1].columns.push(KeyColumn { name: "note".into(), descending: false });
    let mut d = Draft::of(base);
    let before = d.clone();
    let (status, note, server) = (id_of(&d, "status"), id_of(&d, "note"), d.keys()[1].id);
    d.drop_column(status);
    d.drop_column(note);
    d.take_back(DraftLine::Column(status));
    assert_eq!(d.line_state(DraftLine::Key(server)), LineState::Dropped);
    d.take_back(DraftLine::Column(note));
    assert_eq!(d, before);
}

#[test]
fn mysql_restates_the_whole_column() {
    let mut base = orders(Engine::MySql);
    base.columns[3] = SchemaColumn {
        collation: Some("utf8mb4_bin".into()),
        comment: Some("Driver's note".into()),
        default: Some("'none'".into()),
        ..column(Engine::MySql, "note", "varchar(200)", true)
    };
    base.columns.push(SchemaColumn {
        default: Some("CURRENT_TIMESTAMP(6)".into()),
        on_update: Some("CURRENT_TIMESTAMP(6)".into()),
        ..column(Engine::MySql, "seen_at", "timestamp(6)", false)
    });
    let mut d = Draft::of(base);
    let (note, seen) = (id_of(&d, "note"), id_of(&d, "seen_at"));
    d.set_column_type(note, "varchar(300)");
    d.set_column_name(seen, "last_seen_at");
    d.set_nullable(seen, true);
    assert_eq!(
        sql(&d),
        ["ALTER TABLE shop.orders\n  MODIFY COLUMN note varchar(300) COLLATE utf8mb4_bin NULL DEFAULT 'none' COMMENT 'Driver''s note',\n  \
          CHANGE COLUMN seen_at last_seen_at timestamp(6) NULL DEFAULT CURRENT_TIMESTAMP(6) ON UPDATE CURRENT_TIMESTAMP(6)"]
    );
}

#[test]
fn a_locked_column_is_only_dropped() {
    let mut base = orders(Engine::MySql);
    base.columns[3].locked = Some(Locked::Generated);
    let mut d = Draft::of(base);
    let note = id_of(&d, "note");
    d.set_column_name(note, "remark");
    d.set_column_type(note, "text");
    assert!(d.is_unchanged());
    d.drop_column(note);
    assert_eq!(sql(&d), ["ALTER TABLE shop.orders\n  DROP COLUMN note"]);
}

#[test]
fn a_new_table_is_one_create_then_its_index_and_comment() {
    let mut context = orders(Engine::Postgres);
    context.name = String::new();
    let mut d = Draft::new_table(context);
    d.set_name("invoices");
    let total = d.add_column();
    d.set_column_name(total, "total");
    d.set_column_type(total, "numeric(10,2)");
    d.set_nullable(total, false);
    d.set_default(total, jnana_db::ColumnDefault::Expression("0".into()));
    d.set_column_comment(total, "After tax");
    let index = d.add_key(NewKey::Index);
    d.set_key_columns(index, &[(total, false)]);
    assert_eq!(d.line_state(DraftLine::Column(total)), LineState::Unchanged, "nothing is marked in a new table");
    assert_eq!(
        sql(&d),
        [
            "CREATE TABLE public.invoices (\n  id bigint GENERATED BY DEFAULT AS IDENTITY NOT NULL,\n  \
             total numeric(10,2) DEFAULT 0 NOT NULL,\n  CONSTRAINT invoices_pkey PRIMARY KEY (id)\n)",
            "CREATE INDEX invoices_total_idx ON public.invoices (total)",
            "COMMENT ON COLUMN public.invoices.total IS 'After tax'",
        ]
    );
}

#[test]
fn a_created_table_keeps_what_did_not_run() {
    for engine in ENGINES {
        let mut context = orders(engine);
        context.name = String::new();
        let mut d = Draft::new_table(context);
        d.set_name("invoices");
        d.set_comment("Bills");
        let id = d.columns()[0].id;
        let total = d.add_column();
        d.set_column_name(total, "total");
        d.set_column_type(total, types(engine).0);
        d.set_column_comment(total, "After tax");
        for (name, columns) in [("first_idx", vec![(total, false)]), ("second_idx", vec![(total, false), (id, false)])] {
            let index = d.add_key(NewKey::Index);
            d.set_key_name(index, name);
            d.set_key_columns(index, &columns);
        }

        // CREATE TABLE and the first index ran. MySQL's comments are in the
        // CREATE, the others' come after.
        let mut now = orders(engine);
        now.name = n(engine, "invoices");
        let mut there = column(engine, "total", types(engine).0, true);
        if engine == Engine::MySql {
            now.comment = Some("Bills".into());
            there.comment = Some("After tax".into());
        }
        now.columns = vec![now.columns[0].clone(), there];
        now.keys.truncate(1);
        now.keys.push(SchemaKey {
            name: n(engine, "first_idx"),
            kind: KeyKind::Index { unique: false, method: None },
            columns: vec![KeyColumn { name: n(engine, "total"), descending: false }],
            drop_only: None,
        });

        let after = d.onto(now).draft;
        assert!(!after.is_new_table());
        assert_eq!(after.column(total).unwrap().value.name, n(engine, "total"), "lines keep their ids");
        let expected: &[&str] = match engine {
            Engine::Postgres => &[
                "CREATE INDEX second_idx ON public.invoices (total, id)",
                "COMMENT ON TABLE public.invoices IS 'Bills'",
                "COMMENT ON COLUMN public.invoices.total IS 'After tax'",
            ],
            Engine::MySql => &["CREATE INDEX second_idx ON shop.invoices (total, id)"],
            Engine::Oracle => &[
                "CREATE INDEX JNANA.SECOND_IDX ON JNANA.INVOICES (TOTAL, ID)",
                "COMMENT ON TABLE JNANA.INVOICES IS 'Bills'",
                "COMMENT ON COLUMN JNANA.INVOICES.TOTAL IS 'After tax'",
            ],
        };
        assert_eq!(sql(&after), expected, "{engine:?}");
    }
}

#[test]
fn names_are_quoted_only_where_needed() {
    let renamed = |engine: Engine, to: &str| {
        let mut d = Draft::of(orders(engine));
        let status = id_of(&d, "status");
        d.set_column_name(status, to);
        sql(&d).remove(0)
    };
    assert_eq!(renamed(Engine::Postgres, "order"), "ALTER TABLE public.orders RENAME COLUMN status TO \"order\"");
    assert_eq!(renamed(Engine::Postgres, "Total"), "ALTER TABLE public.orders RENAME COLUMN status TO \"Total\"");
    assert_eq!(renamed(Engine::MySql, "order"), "ALTER TABLE shop.orders\n  RENAME COLUMN status TO `order`");
    assert_eq!(renamed(Engine::Oracle, "ORDER"), "ALTER TABLE JNANA.ORDERS RENAME COLUMN STATUS TO \"ORDER\"");
}

#[test]
fn every_reserved_word_is_quoted_by_its_engine() {
    let ident = |e: Engine, w: &str| e.dialect().completion_ident(w);
    for w in ["collate", "verbose", "similar", "freeze", "authorization", "tablesample", "overlaps"] {
        assert_eq!(ident(Engine::Postgres, w), format!("\"{w}\""));
    }
    for w in ["rank", "system", "lateral", "window", "optimize", "master_ssl_verify_server_cert"] {
        assert_eq!(ident(Engine::MySql, w), format!("`{w}`"));
    }
    for w in ["SIZE", "MODE", "ACCESS", "FILE", "COMMENT", "UID"] {
        assert_eq!(ident(Engine::Oracle, w), format!("\"{w}\""));
    }
    for engine in ENGINES {
        for w in ["name", "status", "total"] {
            let w = n(engine, w);
            assert_eq!(ident(engine, &w), w);
        }
    }
}

#[test]
fn problems_are_said_at_their_line() {
    let mut d = Draft::of(orders(Engine::Oracle));
    let (status, note) = (id_of(&d, "status"), id_of(&d, "note"));
    d.set_column_name(note, "STATUS");
    d.set_default(status, jnana_db::ColumnDefault::Identity(Identity::ByDefault));
    let added = d.add_column();
    let problems = d.plan().unwrap_err();
    let has = |line, what| problems.iter().any(|p| p.line == line && p.what == what);
    assert!(has(DraftLine::Column(note), ProblemWhat::NameTaken));
    assert!(has(DraftLine::Column(status), ProblemWhat::IdentityNotAdded));
    assert!(has(DraftLine::Column(added), ProblemWhat::NameMissing));
    assert!(has(DraftLine::Column(added), ProblemWhat::TypeMissing));
}

#[test]
fn a_draft_put_on_a_changed_table_keeps_marks_and_forgets() {
    let engine = Engine::Postgres;
    let mut d = Draft::of(orders(engine));
    let (status, note) = (id_of(&d, "status"), id_of(&d, "note"));
    d.set_column_name(status, "state");
    d.set_column_type(note, "character varying(100)");

    // Someone made the same rename, changed `note` and added a column.
    let mut now = orders(engine);
    now.columns[2].name = "state".into();
    now.keys[1].columns[0].name = "state".into();
    now.columns[3].type_sql = "character varying(50)".into();
    now.columns.push(column(engine, "courier_id", "bigint", true));

    let rebased = d.onto(now);
    let mut d = rebased.draft;
    assert!(rebased.notes.contains(&RebaseNote::AlreadyThere(DraftLine::Column(status))));
    assert!(rebased.notes.contains(&RebaseNote::ColumnAdded("courier_id".into())));
    assert!(rebased.notes.contains(&RebaseNote::ColumnChanged("note".into())));
    assert_eq!(d.line_state(DraftLine::Column(status)), LineState::Unchanged);
    assert_eq!(d.conflicts().len(), 1);
    assert_eq!((d.conflicts()[0].line, d.conflicts()[0].why), (DraftLine::Column(note), ConflictWhy::Changed));
    assert!(d.plan().unwrap_err().iter().any(|p| p.what == ProblemWhat::Conflict));

    d.take_back(DraftLine::Column(note));
    assert!(d.conflicts().is_empty() && d.is_unchanged());
}

#[test]
fn what_ran_is_known_again_in_the_servers_words() {
    let mut d = Draft::of(orders(Engine::Postgres));
    let status = id_of(&d, "status");
    d.set_column_type(status, "varchar(20)");
    d.set_default(status, jnana_db::ColumnDefault::Expression("'open'".into()));
    let added = d.add_column();
    d.set_column_name(added, "code");
    d.set_column_type(added, "int");
    let check = d.add_key(NewKey::Check);
    d.set_check(check, "id > 0");

    let mut now = orders(Engine::Postgres);
    now.columns[2].type_sql = "character varying(20)".into();
    now.columns[2].default = Some("'open'::character varying".into());
    now.columns.push(column(Engine::Postgres, "code", "integer", true));
    now.keys.push(SchemaKey {
        name: "orders_check".into(),
        kind: KeyKind::Check("(id > 0)".into()),
        columns: vec![KeyColumn { name: "id".into(), descending: false }],
        drop_only: None,
    });

    let rebased = d.onto(now.clone());
    assert!(rebased.draft.conflicts().is_empty(), "{:?}", rebased.draft.conflicts());
    assert!(rebased.draft.is_unchanged(), "{:?}", rebased.draft.changed_lines());

    // A condition the server rewrote beyond recognition is known by the run.
    now.keys.last_mut().unwrap().kind = KeyKind::Check("((id >= 1) AND (id <= 9))".into());
    let ran: Vec<DraftLine> = d.plan().unwrap().steps.into_iter().flat_map(|s| s.lines).collect();
    let after = d.onto_after(now, &ran).draft;
    assert!(after.conflicts().is_empty() && after.is_unchanged(), "{:?}", after.changed_lines());
}

#[test]
fn a_change_to_a_column_that_is_gone_is_marked_until_taken_back() {
    let mut d = Draft::of(orders(Engine::MySql));
    let note = id_of(&d, "note");
    d.set_column_type(note, "text");
    let mut now = orders(Engine::MySql);
    now.columns.pop();
    let mut d = d.onto(now).draft;
    assert_eq!(d.conflicts()[0].why, ConflictWhy::Gone);
    assert_eq!(d.line_state(DraftLine::Column(note)), LineState::Changed);
    d.take_back(DraftLine::Column(note));
    assert!(d.is_unchanged() && d.column(note).is_none());
}

#[test]
fn a_saved_draft_reads_back_the_same() {
    for engine in ENGINES {
        let d = mixed(engine);
        let text = d.to_saved();
        assert!(!text.contains('\n') && !text.contains('\t'), "one line");
        assert_eq!(Draft::from_saved(&text), Some(d.clone()));
        // Unknown parts are ignored; another version is no draft.
        let more = text.replacen("\"v\":1,", "\"v\":1,\"later\":true,", 1);
        assert_eq!(Draft::from_saved(&more), Some(d));
        assert_eq!(Draft::from_saved(&text.replacen("\"v\":1,", "\"v\":2,", 1)), None);
    }
    assert_eq!(Draft::from_saved("not json"), None);
}

#[test]
fn checks_are_reads_on_the_table_as_it_is() {
    let mut d = Draft::of(orders(Engine::Postgres));
    let (status, note, customer) = (id_of(&d, "status"), id_of(&d, "note"), id_of(&d, "customer_id"));
    d.set_nullable(note, false);
    d.set_column_type(status, "character varying(20)");
    d.drop_column(customer);
    let checks = d.checks();
    let find = |what: CheckWhat| checks.iter().find(|c| c.what == what).unwrap_or_else(|| panic!("{what:?} in {checks:?}"));
    let nulls = find(CheckWhat::Nulls { column: "note".into() });
    assert_eq!(nulls.sql, "SELECT COUNT(*) FROM public.orders WHERE note IS NULL");
    assert_eq!(nulls.filter.as_deref(), Some("note IS NULL"));
    let long = find(CheckWhat::TooLong { column: "status".into(), limit: 20 });
    assert_eq!(long.filter.as_deref(), Some("char_length(status) > 20"));
    let views = find(CheckWhat::ViewsUsing { column: Some("customer_id".into()) });
    assert!(views.sql.contains("pg_depend") && views.sql.contains("'customer_id'"));
}

#[test]
fn a_typed_oracle_name_is_read_as_oracle_reads_it() {
    let mut base = orders(Engine::Oracle);
    base.columns[3].name = "note".into();
    let mut d = Draft::of(base);
    let (status, note) = (id_of(&d, "status"), id_of(&d, "note"));
    let name = |d: &Draft, id| d.column(id).unwrap().value.name.clone();
    d.set_column_name(status, "orderState");
    assert_eq!(name(&d, status), "ORDERSTATE");
    d.set_column_name(status, "\"orderState\"");
    assert_eq!(name(&d, status), "orderState");
    // Entered again as it is shown, it stays.
    d.set_column_name(status, "orderState");
    assert_eq!(name(&d, status), "orderState");
    // An existing name is never changed.
    d.set_column_name(note, "note");
    assert_eq!(d.line_state(DraftLine::Column(note)), LineState::Unchanged);
    d.set_name("archive");
    assert_eq!(d.name(), "ARCHIVE");

    // Elsewhere a name is as typed.
    let mut d = Draft::of(orders(Engine::Postgres));
    let status = id_of(&d, "status");
    d.set_column_name(status, "orderState");
    assert_eq!(d.column(status).unwrap().value.name, "orderState");
}

#[test]
fn a_narrower_oracle_number_asks_whether_there_are_values() {
    let asks = |to: &str| {
        let mut base = orders(Engine::Oracle);
        base.columns[1].type_sql = "NUMBER(10,2)".into();
        let mut d = Draft::of(base);
        let customer = id_of(&d, "customer_id");
        d.set_column_type(customer, to);
        d.checks().into_iter().find(|c| c.what == CheckWhat::HasValues { column: "CUSTOMER_ID".into() })
    };
    let check = asks("NUMBER(8,2)").expect("less precision");
    assert_eq!(check.sql, "SELECT COUNT(*) FROM JNANA.ORDERS WHERE CUSTOMER_ID IS NOT NULL");
    assert!(asks("NUMBER(10,1)").is_some(), "less scale");
    assert!(asks("NUMBER(12,2)").is_none() && asks("NUMBER").is_none(), "wider");
}

#[test]
fn costs_are_said_only_where_proven_and_on_a_large_table() {
    let widened = |engine: Engine, version: &str, to: &str, rows: i64, bytes: i64| {
        let mut base = orders(engine);
        base.version = version.into();
        (base.row_estimate, base.size_bytes) = (Some(rows), Some(bytes));
        let mut d = Draft::of(base);
        let customer = id_of(&d, "customer_id");
        d.set_column_type(customer, to);
        d.plan().unwrap().steps.remove(0).effects
    };
    let (rows, bytes) = (48_200_000, 2_000_000_000);
    assert_eq!(
        widened(Engine::Postgres, "16.2", "integer", rows, bytes),
        [Effect::RewritesTable { size_bytes: Some(bytes) }]
    );
    assert!(widened(Engine::Postgres, "16.2", "integer", 100, 8192).is_empty(), "a small table");
    let copies = |writes_wait| [Effect::CopiesTable { size_bytes: Some(bytes), writes_wait }];
    assert_eq!(widened(Engine::MySql, "10.11.14-MariaDB", "int", rows, bytes), copies(true));
    assert_eq!(widened(Engine::MySql, "11.4.14-MariaDB", "int", rows, bytes), copies(false));
    assert!(widened(Engine::MySql, "11.2.1-MariaDB", "int", rows, bytes).is_empty(), "not known");
    assert_eq!(widened(Engine::MySql, "8.4.0", "int", rows, bytes), copies(true));
}

#[test]
fn oracle_says_which_step_waits_without_limit_and_drops_identity_alone() {
    let mut d = Draft::of(orders(Engine::Oracle));
    let id = id_of(&d, "id");
    d.set_default(id, jnana_db::ColumnDefault::None);
    let added = d.add_column();
    d.set_column_name(added, "extra");
    d.set_column_type(added, "NUMBER");
    let index = d.add_key(NewKey::Index);
    d.set_key_columns(index, &[(added, false)]);
    let plan = d.plan().unwrap();
    assert_eq!(plan.steps[0].sql, "ALTER TABLE JNANA.ORDERS MODIFY ID DROP IDENTITY");
    let waits: Vec<bool> = plan.steps.iter().map(|s| s.unbounded_wait).collect();
    assert_eq!(waits, [false, true, false]);
}

#[test]
fn a_missing_privilege_is_said_on_its_step() {
    let mut base = orders(Engine::MySql);
    base.limits.no_index = Some("INDEX".into());
    let mut d = Draft::of(base);
    let note = id_of(&d, "note");
    d.set_column_type(note, "text");
    let index = d.add_key(NewKey::Index);
    d.set_key_columns(index, &[(note, false)]);
    let lacks: Vec<Option<String>> = d.plan().unwrap().steps.into_iter().map(|s| s.lacks).collect();
    assert_eq!(lacks, [None, Some("INDEX".to_string())]);
}

#[test]
fn what_hangs_on_a_column_is_shown_going_or_refusing() {
    let engine = Engine::Postgres;
    let mut base = orders(engine);
    // An index on `customer_id` that names `note` only in its condition.
    base.keys.push(SchemaKey {
        name: "orders_noted_idx".into(),
        kind: KeyKind::Index { unique: false, method: None },
        columns: vec![KeyColumn { name: "customer_id".into(), descending: false }],
        drop_only: Some("CREATE INDEX ... WHERE note IS NOT NULL".into()),
    });
    let hangs = |kind, name: &str, refuses| Dependent { column: "note".into(), kind, name: name.into(), refuses };
    base.limits.dependents = vec![
        hangs(DependentKind::Index, "orders_noted_idx", false),
        hangs(DependentKind::Statistics, "orders_stats", false),
        hangs(DependentKind::Policy, "own_rows", true),
    ];
    let mut d = Draft::of(base);
    let note = id_of(&d, "note");
    d.drop_column(note);
    let plan = d.plan().unwrap();
    assert_eq!(plan.steps[0].sql, "DROP INDEX public.orders_noted_idx");
    let drop = plan.steps.last().unwrap();
    let along = Change::DropDependent { column: "note".into(), kind: DependentKind::Statistics, name: "orders_stats".into() };
    assert!(drop.changes.contains(&along), "{:?}", drop.changes);
    let refused = Effect::WillBeRefused { column: "note".into(), kind: DependentKind::Policy, name: "own_rows".into() };
    assert!(drop.effects.contains(&refused), "{:?}", drop.effects);
    d.take_back(DraftLine::Column(note));
    assert!(d.is_unchanged(), "the index comes back with its column");
}

#[test]
fn a_foreign_key_needs_references_on_its_target() {
    let mut base = orders(Engine::Postgres);
    base.limits.no_references = vec![("public".into(), "customers".into())];
    let mut d = Draft::of(base);
    let customer = id_of(&d, "customer_id");
    let target = ForeignRef {
        schema: "public".into(),
        table: "customers".into(),
        columns: vec!["id".into()],
        on_delete: OnDelete::NoAction,
        on_update: OnDelete::NoAction,
    };
    d.set_points_to(customer, Some(target));
    assert_eq!(d.plan().unwrap().steps[0].lacks.as_deref(), Some("REFERENCES on public.customers"));
}

#[test]
fn a_type_the_server_cannot_convert_is_said_beforehand() {
    let refused = |from: &str, to: &str| {
        let mut base = orders(Engine::Postgres);
        base.columns[3].type_sql = from.into();
        base.limits.type_bases = vec![("amount".into(), "numeric".into()), ("mood".into(), String::new())];
        let mut d = Draft::of(base);
        let note = id_of(&d, "note");
        d.set_column_type(note, to);
        let effects = d.plan().unwrap().steps.remove(0).effects;
        effects.iter().any(|e| matches!(e, Effect::WontConvert { .. }))
    };
    for (from, to) in [
        ("text", "integer"),
        ("text", "mood"),
        ("integer", "boolean"),
        ("json", "jsonb"),
        ("integer", "integer[]"),
        ("mood", "amount"),
    ] {
        assert!(refused(from, to), "{from} to {to}");
    }
    for (from, to) in [
        ("text", "varchar(20)"),
        ("integer", "text"),
        ("integer", "amount"),
        ("amount", "bigint"),
        ("date", "timestamptz"),
        ("integer[]", "bigint[]"),
        // Not a type Jnana knows: nothing is said.
        ("text", "citext"),
        ("money", "integer"),
    ] {
        assert!(!refused(from, to), "{from} to {to}");
    }

    let mut d = Draft::of(orders(Engine::Oracle));
    let note = id_of(&d, "note");
    d.set_column_type(note, "NUMBER");
    let what =
        CheckWhat::TypeNeedsEmpty { column: "NOTE".into(), from: "VARCHAR2(200)".into(), to: "NUMBER".into() };
    assert!(d.checks().iter().any(|c| c.what == what), "{:?}", d.checks());
}

#[test]
fn an_index_made_on_a_prefix_is_said_before_and_after() {
    let mut base = orders(Engine::MySql);
    base.version = "10.11.14-MariaDB".into();
    (base.limits.char_bytes, base.limits.index_key_bytes) = (Some(4), Some(3072));
    base.columns[3].type_sql = "varchar(2000)".into();
    let mut d = Draft::of(base.clone());
    let note = id_of(&d, "note");
    let index = d.add_key(NewKey::Index);
    d.set_key_name(index, "note_idx");
    d.set_key_columns(index, &[(note, false)]);
    let step = d.plan().unwrap().steps.remove(0);
    assert!(step.effects.contains(&Effect::IndexesPrefix { column: "note".into(), chars: 768 }), "{:?}", step.effects);

    // A TEXT column has no length to give and is cut the same way.
    let mut long = base.clone();
    long.columns[3].type_sql = "text".into();
    let mut on_text = Draft::of(long);
    let note_there = id_of(&on_text, "note");
    let added = on_text.add_key(NewKey::Index);
    on_text.set_key_columns(added, &[(note_there, false)]);
    let effects = on_text.plan().unwrap().steps.remove(0).effects;
    assert!(effects.contains(&Effect::IndexesPrefix { column: "note".into(), chars: 768 }), "{effects:?}");

    base.keys.push(SchemaKey {
        name: "note_idx".into(),
        kind: KeyKind::Index { unique: false, method: None },
        columns: vec![KeyColumn { name: "note".into(), descending: false }],
        drop_only: Some("note(768)".into()),
    });
    let rebased = d.onto_after(base, &step.lines);
    assert!(rebased.draft.is_unchanged(), "{:?}", rebased.draft.changed_lines());
    let said = RebaseNote::Differs { line: DraftLine::Key(index), name: "note_idx".into(), there: "note(768)".into() };
    assert_eq!(rebased.notes.iter().filter(|n| **n == said).count(), 1, "{:?}", rebased.notes);
}

#[test]
fn a_read_only_oracle_table_keeps_its_columns() {
    let mut base = orders(Engine::Oracle);
    base.limits.read_only_table = true;
    let mut d = Draft::of(base);
    let note = id_of(&d, "note");
    d.drop_column(note);
    assert!(d.plan().unwrap_err().iter().any(|p| p.what == ProblemWhat::TableReadOnly));
}

#[test]
fn a_new_column_that_rows_cannot_take_is_checked() {
    for engine in ENGINES {
        let mut d = Draft::of(orders(engine));
        let required = d.add_column();
        d.set_column_name(required, "required");
        d.set_column_type(required, types(engine).0);
        d.set_nullable(required, false);
        let same = d.add_column();
        d.set_column_name(same, "same");
        d.set_column_type(same, types(engine).0);
        d.set_default(same, jnana_db::ColumnDefault::Expression("7".into()));
        let unique = d.add_key(NewKey::Unique);
        d.set_key_columns(unique, &[(same, false)]);
        let checks = d.checks();
        let refused = engine != Engine::MySql;
        let not_null = CheckWhat::NewNotNull { column: n(engine, "required"), refused };
        let not_null = checks.iter().find(|c| c.what == not_null).unwrap_or_else(|| panic!("{engine:?}: {checks:?}"));
        assert_eq!(not_null.line, DraftLine::Column(required));
        let repeats = CheckWhat::NewRepeats { columns: vec![n(engine, "same")] };
        let repeats = checks.iter().find(|c| c.what == repeats).unwrap_or_else(|| panic!("{engine:?}: {checks:?}"));
        assert_eq!(repeats.line, DraftLine::Key(unique));
        // The column with a default has no empty rows to fill.
        assert_eq!(checks.iter().filter(|c| matches!(c.what, CheckWhat::NewNotNull { .. })).count(), 1);
    }
    let mut d = Draft::of(orders(Engine::Postgres));
    let numbered = d.add_column();
    d.set_column_name(numbered, "numbered");
    d.set_column_type(numbered, "bigint");
    d.set_default(numbered, jnana_db::ColumnDefault::Identity(Identity::ByDefault));
    assert!(d.checks().is_empty(), "the server numbers the rows");
}

/// MySQL under `NO_ZERO_DATE` has no value to fill a new NOT NULL date with.
#[test]
fn a_new_not_null_date_is_refused_where_zero_dates_are() {
    for (no_zero_date, kind, refused) in
        [(true, "date", true), (true, "datetime(6)", true), (true, "timestamp", true), (true, "int", false), (false, "date", false)]
    {
        let mut base = orders(Engine::MySql);
        base.limits.no_zero_date = no_zero_date;
        let mut d = Draft::of(base);
        let added = d.add_column();
        d.set_column_name(added, "day");
        d.set_column_type(added, kind);
        d.set_nullable(added, false);
        let what = CheckWhat::NewNotNull { column: "day".into(), refused };
        assert!(d.checks().iter().any(|c| c.what == what), "{kind} {no_zero_date}: {:?}", d.checks());
    }
}

#[test]
fn a_new_not_null_geometry_is_refused_by_mysql() {
    for (kind, refused) in [("point", true), ("geometry", true), ("multipolygon", true), ("point srid 4326", true), ("json", false)] {
        let mut d = Draft::of(orders(Engine::MySql));
        let added = d.add_column();
        d.set_column_name(added, "place");
        d.set_column_type(added, kind);
        d.set_nullable(added, false);
        let what = CheckWhat::NewNotNull { column: "place".into(), refused };
        assert!(d.checks().iter().any(|c| c.what == what), "{kind}: {:?}", d.checks());
    }
}

#[test]
fn each_type_of_the_list_says_how_it_suits_the_column() {
    use jnana_db::{FitContext, KeyTarget, Risk, TypeFit, Unfit};
    let none = FitContext::default();
    let fit = |engine: Engine, from: &str, to: &str, context: &FitContext| {
        let mut base = orders(engine);
        base.columns[3].type_sql = from.into();
        let mut d = Draft::of(base);
        let note = id_of(&d, "note");
        // Judged against the server's type, whatever was typed in between.
        d.set_column_type(note, to);
        d.type_fit(note, to, context)
    };
    let pg = |from: &str, to: &str| fit(Engine::Postgres, from, to, &none);
    assert_eq!(pg("integer", "bigint"), TypeFit::Fits);
    assert_eq!(pg("character varying(20)", "text"), TypeFit::Fits);
    assert_eq!(pg("bigint", "integer"), TypeFit::DependsOnValues(Risk::OutOfRange));
    assert_eq!(pg("text", "character varying(20)"), TypeFit::DependsOnValues(Risk::Longer));
    assert_eq!(pg("numeric(10,2)", "numeric(8,2)"), TypeFit::DependsOnValues(Risk::OutOfRange));
    assert_eq!(pg("numeric(10,2)", "numeric(12,1)"), TypeFit::DependsOnValues(Risk::Rounded));
    assert_eq!(pg("text", "integer"), TypeFit::WontConvert(Unfit::NeedsUsing));
    assert_eq!(pg("text", "citext"), TypeFit::Unknown);

    let my = |from: &str, to: &str| fit(Engine::MySql, from, to, &none);
    assert_eq!(my("int", "bigint"), TypeFit::Fits);
    assert_eq!(my("int", "int unsigned"), TypeFit::DependsOnValues(Risk::OutOfRange));
    assert_eq!(my("varchar(20)", "int"), TypeFit::DependsOnValues(Risk::Parsed));
    assert_eq!(my("varchar(20)", "text"), TypeFit::Fits);
    assert_eq!(my("text", "varchar(100)"), TypeFit::DependsOnValues(Risk::Longer));

    let ora = |from: &str, to: &str| fit(Engine::Oracle, from, to, &none);
    assert_eq!(ora("NUMBER(10)", "NUMBER(19)"), TypeFit::Fits);
    assert_eq!(ora("NUMBER(10)", "NUMBER(5)"), TypeFit::DependsOnValues(Risk::HasValues));
    assert_eq!(ora("VARCHAR2(20)", "NUMBER"), TypeFit::WontConvert(Unfit::NeedsEmpty));
    assert_eq!(ora("VARCHAR2(20)", "VARCHAR2(10)"), TypeFit::DependsOnValues(Risk::Longer));
    // To a national type nothing is certain either way, and the plan's checks
    // don't claim an empty column is needed. The way back is refused.
    assert_eq!(ora("VARCHAR2(20)", "NVARCHAR2(100)"), TypeFit::DependsOnValues(Risk::Parsed));
    assert_eq!(ora("CHAR(1)", "NVARCHAR2(100)"), TypeFit::DependsOnValues(Risk::Parsed));
    assert_eq!(ora("VARCHAR2(20)", "NCHAR(10)"), TypeFit::DependsOnValues(Risk::Longer));
    assert_eq!(ora("NVARCHAR2(20)", "VARCHAR2(100 CHAR)"), TypeFit::WontConvert(Unfit::NeedsEmpty));
    assert_eq!(ora("NCHAR(4)", "CHAR(10)"), TypeFit::WontConvert(Unfit::NeedsEmpty));
    let mut base = orders(Engine::Oracle);
    base.columns[3].type_sql = "NVARCHAR2(20)".into();
    let mut back = Draft::of(base);
    let note = id_of(&back, "note");
    back.set_column_type(note, "VARCHAR2(100)");
    assert!(back.checks().iter().any(|c| matches!(c.what, CheckWhat::TypeNeedsEmpty { .. })), "{:?}", back.checks());
    let mut crossing = Draft::of(orders(Engine::Oracle));
    let note = id_of(&crossing, "note");
    crossing.set_column_type(note, "NVARCHAR2(200)");
    assert!(crossing.checks().iter().all(|c| !matches!(c.what, CheckWhat::TypeNeedsEmpty { .. })));
    let empty = FitContext { empty: true, ..Default::default() };
    assert_eq!(fit(Engine::Oracle, "VARCHAR2(20)", "NUMBER", &empty), TypeFit::Fits);

    // A new column has no values; its default and key still count.
    let mut d = Draft::of(orders(Engine::Postgres));
    let added = d.add_column();
    d.set_default(added, jnana_db::ColumnDefault::Expression("'none'".into()));
    assert_eq!(d.type_fit(added, "text", &none), TypeFit::Fits);
    assert_eq!(d.type_fit(added, "integer", &none), TypeFit::WontConvert(Unfit::Default));
    let customer = id_of(&d, "customer_id");
    let target = ForeignRef {
        schema: "public".into(),
        table: "customers".into(),
        columns: vec!["id".into()],
        on_delete: OnDelete::NoAction,
        on_update: OnDelete::NoAction,
    };
    d.set_points_to(customer, Some(target));
    let targets = [KeyTarget {
        schema: "public".into(),
        table: "customers".into(),
        columns: vec!["id".into()],
        types: vec!["bigint".into()],
        primary: true,
    }];
    let context = FitContext { targets: &targets, ..Default::default() };
    assert_eq!(d.target_type(customer, &context).as_deref(), Some("bigint"));
    assert!(matches!(d.type_fit(customer, "text", &context), TypeFit::WontConvert(Unfit::TargetType { .. })));
}

#[test]
fn each_engine_offers_only_what_it_has() {
    let pg = Offer::of(Engine::Postgres, "17.2");
    let my = Offer::of(Engine::MySql, "8.4.0");
    let ora = Offer::of(Engine::Oracle, "Oracle 23.4.0.0.0");
    assert_eq!((pg.reorder, my.reorder, ora.reorder), (false, true, false));
    assert!(pg.on_delete.contains(&OnDelete::SetDefault));
    assert!(!my.on_delete.contains(&OnDelete::SetDefault) && !ora.on_delete.contains(&OnDelete::SetDefault));
    assert_eq!(my.identity.1, "auto_increment");
    assert!(my.checks && !Offer::of(Engine::MySql, "8.0.15").checks);
    assert!(Offer::of(Engine::MySql, "10.11.6-MariaDB").checks);
    assert!(pg.all_or_nothing && !my.all_or_nothing && !ora.all_or_nothing);
}
