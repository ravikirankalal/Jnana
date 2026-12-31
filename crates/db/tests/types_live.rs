//! The data type check: every type of the chosen server, through every way a
//! value travels in Jnana, told as one table of type and way and a list of
//! the differences.
//!
//! `JNANA_LIVE_TESTS=1 cargo test -p jnana-db --test types_live -- --nocapture`
//!
//! The server is `JNANA_TYPES_ENGINE` (`postgres`, the default, `mysql`,
//! `mariadb` or `oracle`) with
//! `JNANA_TYPES_HOST`, `_PORT`, `_USER`, `_PASSWORD` and `_DATABASE`; what is
//! left out is the local test server of that engine. It makes only tables
//! and types whose names start `jnana_ty_`, and drops them.
//!
//! Children: `env` (which server), `spec` (the shape of an engine's tables),
//! `db` (the one session), `report` (the table and the list), `run` (the order
//! of the ways), `read` (shown, literal, type names), `write` (edits, undo,
//! keys), `out` (export), `query` (filter, sort), `catalog` (completeness,
//! offered types, same names), and `postgres`, `mysql`, `mariadb` and
//! `oracle` (their types).
//!
//! Not here: how values travel (`crates/db/src`, `crates/query`); the other
//! live tests (`live.rs`).

#![recursion_limit = "256"]

#[path = "types_live/catalog.rs"]
mod catalog;
#[path = "types_live/db.rs"]
mod db;
#[path = "types_live/env.rs"]
mod env;
#[path = "types_live/mariadb.rs"]
mod mariadb;
#[path = "types_live/mysql.rs"]
mod mysql;
#[path = "types_live/oracle.rs"]
mod oracle;
#[path = "types_live/out.rs"]
mod out;
#[path = "types_live/postgres.rs"]
mod postgres;
#[path = "types_live/query.rs"]
mod query;
#[path = "types_live/read.rs"]
mod read;
#[path = "types_live/report.rs"]
mod report;
#[path = "types_live/run.rs"]
mod run;
#[path = "types_live/spec.rs"]
mod spec;
#[path = "types_live/write.rs"]
mod write;

#[test]
fn live_data_types() {
    if !std::env::var("JNANA_LIVE_TESTS").is_ok_and(|v| v == "1") {
        eprintln!("skipped: set JNANA_LIVE_TESTS=1 to run live database tests");
        return;
    }
    let server = env::server();
    let Some(spec) = spec_for(&server.engine_word) else {
        panic!("JNANA_TYPES_ENGINE={}: no type tables for it yet", server.engine_word);
    };
    // A thread of its own: the edit calls run on the caller's stack, which is
    // deep in a debug build.
    let report = std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(move || jnana_db::runtime().block_on(run::all(&server, &spec)))
        .expect("thread")
        .join()
        .expect("the check ran to its end");
    println!("{}", report.render());
    assert!(!report.failed(), "data types: see the table and the differences above");
}

fn spec_for(engine: &str) -> Option<spec::Spec> {
    match engine {
        "postgres" => Some(postgres::spec()),
        "mysql" => Some(mysql::spec()),
        "mariadb" => Some(mariadb::spec()),
        "oracle" => Some(oracle::spec()),
        _ => None,
    }
}
