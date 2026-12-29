//! PostgreSQL's dialect (moved from the `match engine` arms of `sql.rs`,
//! `safety.rs`, `gate.rs`, `session.rs` and `sql/table_query.rs`).

use std::ops::Range;

use crate::bind::Bind;
use crate::engine::{Dialect, LiteralStyle, single_quoted};
use crate::gate::{Guard, assigns, has_pair, switch_words};
use crate::safety::{ClassRules, SafetyCheck, StatementClass, classify_by, words};
use crate::session::TxnStep;
use crate::sql::{self, LexRules, TxnEffect};
use crate::{ConnectionProfile, Engine, Plan};

pub(crate) struct PgDialect;

const CLASS: ClassRules = ClassRules { select_into_writes: true, begin_is_block: false };

impl Dialect for PgDialect {
    fn engine(&self) -> Engine {
        Engine::Postgres
    }

    fn lex_rules(&self) -> &'static LexRules {
        &LexRules::STANDARD
    }

    fn classify(&self, stmt: &str) -> StatementClass {
        classify_by(stmt, self.lex_rules(), CLASS)
    }

    /// Autocommit: only `BEGIN` / `START TRANSACTION` open a transaction;
    /// `COMMIT`, `ROLLBACK`, `END`, `ABORT` close it.
    fn txn_effect(&self, stmt: &str) -> TxnEffect {
        let (common, first, second) = sql::txn_effect_common(stmt);
        if let Some(e) = common {
            return e;
        }
        match first.as_str() {
            "BEGIN" => TxnEffect::Opens,
            "START" if second == "TRANSACTION" => TxnEffect::Opens,
            "END" | "ABORT" => TxnEffect::Closes,
            _ => TxnEffect::None,
        }
    }

    fn txn_step(&self, stmt: &str, _autocommit_off: bool) -> TxnStep {
        TxnStep::explicit(stmt, self.txn_effect(stmt), false, true)
    }

    /// PostgreSQL DDL is transactional.
    fn implicit_commit(&self, _stmt: &str) -> bool {
        false
    }

    /// The verb of a statement that cannot run inside a transaction block
    /// (`VACUUM`, `CREATE INDEX CONCURRENTLY`, `CREATE DATABASE`, `ALTER
    /// SYSTEM`, `DISCARD ALL`…), for the refusal on a confirm-commits connection.
    fn outside_transaction_verb(&self, stmt: &str) -> Option<String> {
        let w = words(stmt, Engine::Postgres);
        let at = |i: usize| w.get(i).map(String::as_str).unwrap_or("");
        let concurrently = w.iter().any(|x| x == "CONCURRENTLY");
        let verb = match (at(0), at(1)) {
            ("VACUUM", _) => "VACUUM".to_string(),
            ("CREATE" | "DROP", "DATABASE" | "TABLESPACE") => format!("{} {}", at(0), at(1)),
            ("CREATE", "UNIQUE") if at(2) == "INDEX" && concurrently => "CREATE INDEX CONCURRENTLY".into(),
            ("CREATE" | "DROP", "INDEX") if concurrently => format!("{} INDEX CONCURRENTLY", at(0)),
            ("REINDEX", "DATABASE" | "SYSTEM") => format!("REINDEX {}", at(1)),
            ("REINDEX", _) if concurrently => "REINDEX CONCURRENTLY".into(),
            ("ALTER", "SYSTEM") => "ALTER SYSTEM".into(),
            ("DISCARD", "ALL") => "DISCARD ALL".into(),
            ("CLUSTER", "") => "CLUSTER".into(),
            ("ALTER", "TYPE") if w.windows(2).any(|p| p[0] == "ADD" && p[1] == "VALUE") => "ALTER TYPE … ADD VALUE".into(),
            _ => return None,
        };
        Some(verb)
    }

    fn switches_read_only_off(&self, stmt: &str) -> bool {
        const NAMES: [&str; 2] = ["DEFAULT_TRANSACTION_READ_ONLY", "TRANSACTION_READ_ONLY"];
        const OFF: [&str; 8] = ["OFF", "FALSE", "0", "NO", "N", "F", "DEFAULT", "OF"];
        let w = switch_words(stmt, Engine::Postgres);
        let first = w.first().map(String::as_str).unwrap_or("");
        let second = w.get(1).map(String::as_str).unwrap_or("");
        let read_write = has_pair(&w, "READ", "WRITE");
        let set_config = w
            .windows(3)
            .any(|p| p[0] == "SET_CONFIG" && p[1] == "(" && NAMES.contains(&p[2].trim().to_ascii_uppercase().as_str()));
        set_config
            || (first == "SET" && (second == "CHARACTERISTICS" || second == "TRANSACTION") && read_write)
            || (matches!(first, "BEGIN" | "START") && read_write)
            || assigns(&w, &NAMES, &OFF)
            || (first == "RESET" && (NAMES.contains(&second) || second == "ALL"))
            || (first == "DISCARD" && second == "ALL")
    }

    /// A failed COMMIT always ends the transaction.
    fn failed_commit_rolled_back(&self, _message: &str) -> bool {
        true
    }

    /// `SET`/`RESET` of `search_path` (or `SET SCHEMA`), `RESET ALL`,
    /// `DISCARD ALL`, `set_config('search_path', …)`, and `ROLLBACK`/`ABORT`
    /// (which undo a `SET` made inside the transaction).
    fn may_change_session_schema(&self, stmt: &str) -> bool {
        let w = sql::leading_keywords(stmt, 3);
        let word = |i: usize| w.get(i).map(String::as_str).unwrap_or("");
        let lower = stmt.to_lowercase();
        match word(0) {
            "SET" | "RESET" => lower.contains("search_path") || word(1) == "SCHEMA" || (word(0) == "RESET" && word(1) == "ALL"),
            "DISCARD" => word(1) == "ALL",
            "ROLLBACK" | "ABORT" => true,
            "SELECT" => lower.contains("set_config") && lower.contains("search_path"),
            _ => false,
        }
    }

    fn guard_statements(&self, guard: Guard) -> (Option<&'static str>, Option<&'static str>) {
        match guard {
            Guard::None => (None, None),
            Guard::ReadTxn => (Some("BEGIN READ ONLY"), Some("ROLLBACK")),
            Guard::Begin => (Some("BEGIN"), None),
            // Never chosen here: autocommit ends a bare read ([`crate::gate::guard`]).
            Guard::EndRead => (None, None),
        }
    }

    /// Standard quoting: lower-case simple names bare.
    fn quote_ident(&self, ident: &str) -> String {
        sql::quote_ident_standard(ident)
    }

    /// `E'…'` with a backslash in it: that reads the same whether
    /// `standard_conforming_strings` is on or off.
    fn quote_literal(&self, s: &str, _style: LiteralStyle) -> String {
        if s.contains('\\') { format!("E{}", single_quoted(s, true)) } else { single_quoted(s, false) }
    }

    fn literal(&self, type_name: &str, value: Option<&str>, style: LiteralStyle) -> String {
        // Bytes, as an `E` string, which reads the same with
        // `standard_conforming_strings` on or off.
        if type_name.eq_ignore_ascii_case("bytea")
            && let Some(hex) = value.and_then(|v| v.trim().strip_prefix("\\x"))
            && hex.len() % 2 == 0
            && hex.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return format!("E'\\\\x{}'::bytea", hex.to_ascii_uppercase());
        }
        crate::engine::common_literal(self, type_name, value, style, "TRUE", "FALSE")
    }

    /// `CAST($n AS <base type>)`, the value sent as text, so the server
    /// converts it by the column's type (without modifiers: a cast to
    /// `varchar(5)` would truncate silently); a bare `$n` without a type.
    fn placeholder(&self, n: usize, bind: &Bind) -> String {
        match bind.bind_type.as_deref().filter(|t| !t.is_empty()) {
            Some(t) => format!("CAST(${n} AS {t})"),
            None => format!("${n}"),
        }
    }

    fn insert_defaults(&self, table: &str, _first_column: &str) -> String {
        format!("INSERT INTO {table} DEFAULT VALUES")
    }

    fn limit_clause(&self, limit: usize) -> String {
        format!(" LIMIT {limit}")
    }

    fn page_clause(&self, offset: usize, count: usize) -> String {
        format!(" LIMIT {count} OFFSET {offset}")
    }

    fn like_condition(&self, col: &str, pattern: &str, negate: bool, text_column: bool) -> String {
        let not = if negate { "NOT " } else { "" };
        let col = if text_column { col.to_string() } else { format!("CAST({col} AS TEXT)") };
        format!("{col} {not}ILIKE {pattern} ESCAPE '!'")
    }

    fn bool_condition(&self, col: &str, value: bool) -> String {
        format!("{col} IS {}", if value { "TRUE" } else { "FALSE" })
    }

    /// `SET search_path TO <schema>[, <rest>]`: the session's other path
    /// entries are kept after the new head (minus `schema` itself).
    fn schema_switch_sql(&self, schema: &str, search_path: Option<&str>) -> String {
        let mut parts = vec![self.quote_ident(schema)];
        if let Some(path) = search_path {
            parts.extend(sql::split_search_path(path).into_iter().filter(|entry| !sql::search_path_names(entry, schema)));
        }
        format!("SET search_path TO {}", parts.join(", "))
    }

    fn current_schema_sql(&self) -> &'static str {
        "SELECT current_schema(), current_setting('search_path')"
    }

    fn current_schema_reads_path(&self) -> bool {
        true
    }

    fn extra_keyword_ranges(&self, sql: &str) -> Vec<Range<usize>> {
        sql::clause_keyword_ranges(sql, self.lex_rules(), false)
    }

    fn setup_statements(&self, p: &ConnectionProfile, _mariadb: bool) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(t) = p.statement_timeout {
            out.push(format!("SET statement_timeout = {}", t.as_millis().max(1)));
        }
        let path = p.engine_settings.postgres.search_path.trim();
        match (p.opens_in(), path.is_empty()) {
            // Opens in first, then the configured path…
            (Some(schema), false) => out.push(self.schema_switch_sql(schema, Some(path))),
            // …or the server's, which only the server knows.
            (Some(schema), true) => out.push(format!(
                "SELECT set_config('search_path', '{}' || ', ' || current_setting('search_path'), false)",
                self.quote_ident(schema).replace('\'', "''")
            )),
            (None, false) => out.push(format!("SET search_path TO {path}")),
            (None, true) => {}
        }
        out
    }

    fn safety_statements(&self, p: &ConnectionProfile) -> Vec<String> {
        if p.read_only { vec!["SET SESSION CHARACTERISTICS AS TRANSACTION READ ONLY".into()] } else { Vec::new() }
    }

    fn safety_checks(&self, p: &ConnectionProfile, _version: &str) -> Vec<SafetyCheck> {
        if !p.read_only {
            return Vec::new();
        }
        vec![
            SafetyCheck {
                sql: "SHOW default_transaction_read_only",
                expect: "on",
                restore: "SET SESSION CHARACTERISTICS AS TRANSACTION READ ONLY",
                detail: crate::safety::READ_ONLY_NOT_SET,
            },
            // The default covers later transactions only: one the profile's
            // SQL left open (BEGIN) stays read-write. Outside a transaction
            // this reads the default.
            SafetyCheck {
                sql: "SHOW transaction_read_only",
                expect: "on",
                restore: "SET SESSION CHARACTERISTICS AS TRANSACTION READ ONLY",
                detail: crate::safety::READ_ONLY_TXN_OPEN,
            },
        ]
    }

    fn explain_sql(&self, stmt: &str, analyze: bool, _mariadb: bool) -> Option<String> {
        Some(if analyze { format!("EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON) {stmt}") } else { format!("EXPLAIN (FORMAT JSON) {stmt}") })
    }

    fn parse_plan(&self, raw: &str, analyze: bool, _mariadb: bool) -> anyhow::Result<Plan> {
        super::plan::parse_postgres(raw, analyze)
    }
}
