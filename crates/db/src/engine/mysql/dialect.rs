//! MySQL's dialect (moved from the `match engine` arms of `sql.rs`,
//! `safety.rs`, `gate.rs`, `session.rs` and `sql/table_query.rs`).

use crate::bind::Bind;
use crate::engine::{Dialect, LiteralStyle, common_literal, single_quoted};
use crate::gate::{Guard, assigns, has_pair, switch_words};
use crate::safety::{ClassRules, Lexeme, SafetyCheck, StatementClass, classify_by, lexemes, mariadb_before_11_1, quote, words};
use crate::session::TxnStep;
use crate::sql::{self, LexRules, TxnEffect};
use crate::{ConnectionProfile, Engine, Plan, ValueKind};

/// A BIT column's value as the grid shows it (its number).
pub(crate) fn bit_value(type_name: &str, value: &str) -> Option<u64> {
    type_name.eq_ignore_ascii_case("BIT").then(|| value.trim().parse().ok()).flatten()
}

/// The hex digits of a `0x…` value in a column whose bytes are shown so.
pub(crate) fn hex_digits<'a>(type_name: &str, value: &'a str) -> Option<&'a str> {
    let bytes = ValueKind::from_type_name(type_name) == ValueKind::Binary
        || ["GEOMETRY", "VECTOR"].iter().any(|t| type_name.eq_ignore_ascii_case(t));
    let hex = value.trim().strip_prefix("0x").filter(|_| bytes)?;
    (hex.len() % 2 == 0 && hex.bytes().all(|b| b.is_ascii_hexdigit())).then_some(hex)
}

pub(crate) struct MyDialect;

pub(crate) static LEX: LexRules = LexRules {
    hash_comments: true,
    slash_blocks: false,
    q_quotes: false,
    backslash_escapes: true,
    backticks: true,
    dollar_quotes: false,
    colon_params: false,
    executable_comments: true,
    compound_blocks: true,
    nested_comments: false,
    dash_needs_space: true,
    cr_ends_comment: false,
    e_strings: false,
    atomic_bodies: false,
    ansi_quotes: false,
    executable_inline: false,
};

const CLASS: ClassRules = ClassRules { select_into_writes: true, begin_is_block: false };

impl Dialect for MyDialect {
    fn engine(&self) -> Engine {
        Engine::MySql
    }

    fn lex_rules(&self) -> &'static LexRules {
        &LEX
    }

    fn classify(&self, stmt: &str) -> StatementClass {
        // A `SET STATEMENT` whose statement can't be found: a write.
        let Some(stmt) = run_by(stmt) else { return StatementClass::Write };
        let class = classify_by(stmt, &LEX, CLASS);
        if !class.writes() && changes_the_server(stmt) { StatementClass::Write } else { class }
    }

    /// Autocommit: `BEGIN` / `START TRANSACTION` open a transaction; what
    /// [`Self::implicit_commit`] names closes it.
    fn txn_effect(&self, stmt: &str) -> TxnEffect {
        let Some(stmt) = run_by(stmt) else { return TxnEffect::None };
        let (common, first, second) = sql::txn_effect_common(stmt);
        if let Some(e) = common {
            return e;
        }
        match first.as_str() {
            // `BEGIN NOT ATOMIC` is a block: the server says what it did.
            "BEGIN" if second == "NOT" => TxnEffect::None,
            "BEGIN" => TxnEffect::Opens,
            "START" if second == "TRANSACTION" => TxnEffect::Opens,
            _ if self.implicit_commit(stmt) => TxnEffect::Closes,
            _ => TxnEffect::None,
        }
    }

    /// BEGIN commits an open transaction first. With autocommit off (a
    /// confirm-commits connection, decision D8) a write, or a session
    /// statement that reads tables (`SET @x = (SELECT f())`), opens one too.
    fn txn_step(&self, stmt: &str, autocommit_off: bool) -> TxnStep {
        // Changes the server and no transaction: it opens none.
        if at_once_without_commit(stmt).is_some() {
            return TxnStep::None;
        }
        let Some(stmt) = run_by(stmt) else {
            return if autocommit_off { TxnStep::Opens } else { TxnStep::None };
        };
        let effect = self.txn_effect(stmt);
        let begin_commits = effect == TxnEffect::Opens && self.classify(stmt) == StatementClass::Transaction;
        let step = TxnStep::explicit(stmt, effect, begin_commits, true);
        if step != TxnStep::None || !autocommit_off {
            return step;
        }
        let class = self.classify(stmt);
        // A `SET` of the server's settings (a write) opens nothing by itself.
        let set = lexemes(stmt, Engine::MySql).first().is_some_and(|l| l.text == "SET");
        let opens = class == StatementClass::Write && !set
            || (matches!(class, StatementClass::Session | StatementClass::Write)
                && lexemes(stmt, Engine::MySql).iter().any(|l| l.text == "SELECT"));
        if opens { TxnStep::Opens } else { TxnStep::None }
    }

    /// The one list of what commits by itself (MySQL's "statements that
    /// cause an implicit commit", `BEGIN` and `SET autocommit` aside): DDL,
    /// accounts and grants, `LOCK` / `UNLOCK TABLES`, table maintenance,
    /// `FLUSH`, `RESET`, `CACHE INDEX`, `LOAD INDEX`, plugins. A temporary
    /// table's `CREATE` or `DROP` commits nothing.
    fn at_once_verb(&self, stmt: &str) -> Option<String> {
        at_once_without_commit(stmt).map(str::to_string)
    }

    fn implicit_commit(&self, stmt: &str) -> bool {
        let Some(stmt) = run_by(stmt) else { return false };
        let w = words(stmt, Engine::MySql);
        let at = |i: usize| w.get(i).map(String::as_str).unwrap_or("");
        match at(0) {
            "CREATE" | "DROP" if at(1) == "TEMPORARY" || (at(1) == "OR" && at(3) == "TEMPORARY") => false,
            // A prepared statement's name, not a thing in the schema.
            "DROP" if at(1) == "PREPARE" => false,
            "LOCK" | "UNLOCK" => matches!(at(1), "TABLES" | "TABLE"),
            "ANALYZE" | "CHECK" => at(1) == "TABLE" || (matches!(at(1), "NO_WRITE_TO_BINLOG" | "LOCAL") && at(2) == "TABLE"),
            "FLUSH" | "INSTALL" | "UNINSTALL" | "CLONE" => true,
            "IMPORT" => at(1) == "TABLE",
            // MariaDB's BACKUP STAGE and BACKUP LOCK.
            "BACKUP" => matches!(at(1), "STAGE" | "LOCK" | "UNLOCK"),
            "START" | "STOP" => matches!(at(1), "REPLICA" | "SLAVE" | "GROUP_REPLICATION"),
            "CHANGE" => matches!(at(1), "MASTER" | "REPLICATION"),
            "RESET" => at(1) != "PERSIST",
            // PURGE BINARY LOGS commits on neither MySQL nor MariaDB.
            "PURGE" => false,
            "CACHE" | "LOAD" => at(1) == "INDEX",
            "SET" => at(1) == "PASSWORD" || (at(1) == "DEFAULT" && at(2) == "ROLE"),
            _ => self.classify(stmt) == StatementClass::Ddl,
        }
    }

    fn switches_read_only_off(&self, stmt: &str) -> bool {
        const NAMES: [&str; 2] = ["TRANSACTION_READ_ONLY", "TX_READ_ONLY"];
        const OFF: [&str; 4] = ["0", "OFF", "FALSE", "DEFAULT"];
        let w = switch_words(stmt, Engine::MySql);
        let first = w.first().map(String::as_str).unwrap_or("");
        let second = w.get(1).map(String::as_str).unwrap_or("");
        let read_write = has_pair(&w, "READ", "WRITE");
        (first == "SET" && w.iter().take(3).any(|x| x == "TRANSACTION") && read_write)
            || (first == "START" && second == "TRANSACTION" && read_write)
            || assigns(&w, &NAMES, &OFF)
    }

    fn switches_autocommit_on(&self, stmt: &str) -> bool {
        assigns(&switch_words(stmt, Engine::MySql), &["AUTOCOMMIT"], &["1", "ON", "TRUE", "DEFAULT"])
    }

    /// A deadlock, error 1213, and MariaDB's 1020 "Record has changed since
    /// last read" (`innodb_snapshot_isolation`), which takes savepoints too
    /// (read from the `ERROR 1213 (40001): ...` prefix the driver renders, so
    /// localized messages are recognized too). Where the server can be asked
    /// whether one is still open, its answer outranks this.
    fn server_rolled_back(&self, message: &str) -> bool {
        message.starts_with("ERROR 1213 ") || message.starts_with("ERROR 1020 ")
    }

    /// A COMMIT refused by group replication (3100) is rolled back by the
    /// server. Any other failure says nothing by itself: a COMMIT stopped
    /// midway (1317, KILL QUERY) may have been saved all the same.
    fn failed_commit_rolled_back(&self, message: &str) -> bool {
        message.starts_with("ERROR 3100 ")
    }

    /// An engine's error during COMMIT (1180), a lock wait that timed out
    /// (1205), or a stop or time limit (1317, 3024, 1969): each can be the
    /// implicit commit's own. A deadlock (1213) or a refusal (3100) mostly
    /// comes after that commit (CREATE TABLE … SELECT), on Galera maybe not.
    fn commit_unproven(&self, message: &str) -> bool {
        ["ERROR 1180 ", "ERROR 1205 ", "ERROR 1213 ", "ERROR 1317 ", "ERROR 3024 ", "ERROR 3100 ", "ERROR 1969 "]
            .iter()
            .any(|code| message.starts_with(code))
    }

    /// `USE`, and `DROP DATABASE` / `DROP SCHEMA` (of the current one).
    fn may_change_session_schema(&self, stmt: &str) -> bool {
        let w = sql::leading_keywords(stmt, 3);
        let word = |i: usize| w.get(i).map(String::as_str).unwrap_or("");
        match word(0) {
            "USE" => true,
            "DROP" => matches!(word(1), "DATABASE" | "SCHEMA"),
            _ => false,
        }
    }

    fn guard_statements(&self, guard: Guard) -> (Option<&'static str>, Option<&'static str>) {
        match guard {
            Guard::None => (None, None),
            // COMMIT, not ROLLBACK: the server refuses every write to a
            // table that stays, so all a COMMIT can keep is what a function
            // wrote in a temporary table, which a ROLLBACK would undo.
            Guard::ReadTxn => (Some("START TRANSACTION READ ONLY"), Some("COMMIT")),
            Guard::Begin => (Some("START TRANSACTION"), None),
            Guard::EndRead => (None, Some("ROLLBACK")),
        }
    }

    fn quote_ident(&self, ident: &str) -> String {
        format!("`{}`", ident.replace('`', "``"))
    }

    /// Backslashes are doubled unless the session runs with `NO_BACKSLASH_ESCAPES`.
    fn quote_literal(&self, s: &str, style: LiteralStyle) -> String {
        single_quoted(s, style.mysql_backslash_escapes)
    }

    fn literal(&self, type_name: &str, value: Option<&str>, style: LiteralStyle) -> String {
        if let Some(v) = value {
            // A string would be stored as its characters, not the number or
            // the bytes it stands for.
            if let Some(n) = bit_value(type_name, v) {
                return n.to_string();
            }
            if let Some(hex) = hex_digits(type_name, v) {
                return format!("X'{hex}'");
            }
        }
        common_literal(self, type_name, value, style, "1", "0")
    }

    fn placeholder(&self, _n: usize, _bind: &Bind) -> String {
        "?".into()
    }

    fn insert_defaults(&self, table: &str, _first_column: &str) -> String {
        format!("INSERT INTO {table} () VALUES ()")
    }

    fn limit_clause(&self, limit: usize) -> String {
        format!(" LIMIT {limit}")
    }

    fn page_clause(&self, offset: usize, count: usize) -> String {
        format!(" LIMIT {count} OFFSET {offset}")
    }

    fn like_condition(&self, col: &str, pattern: &str, negate: bool, _text_column: bool) -> String {
        let not = if negate { "NOT " } else { "" };
        format!("{col} {not}LIKE {pattern} ESCAPE '!'")
    }

    fn bool_condition(&self, col: &str, value: bool) -> String {
        format!("{col} IS {}", if value { "TRUE" } else { "FALSE" })
    }

    fn schema_switch_sql(&self, schema: &str, _search_path: Option<&str>) -> String {
        format!("USE {}", self.quote_ident(schema))
    }

    fn current_schema_sql(&self) -> &'static str {
        "SELECT DATABASE()"
    }

    /// Ordinary names need no backticks; reserved words (`order`, `key`,
    /// `group`, any case) do.
    fn completion_ident(&self, name: &str) -> String {
        // A name of digits only reads as a number.
        let plain = name.chars().any(|c| !c.is_ascii_digit())
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            && !crate::sql::is_keyword(name)
            && !crate::reserved::is_reserved(Engine::MySql, name);
        if plain { name.to_string() } else { self.quote_ident(name) }
    }

    /// Timeout (MariaDB's variable or MySQL's) and the profile's SQL mode.
    fn setup_statements(&self, p: &ConnectionProfile, mariadb: bool) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(t) = p.statement_timeout {
            if mariadb {
                out.push(format!("SET SESSION max_statement_time = {:.3}", t.as_secs_f64().max(0.001)));
            } else {
                out.push(format!("SET SESSION max_execution_time = {}", t.as_millis().max(1)));
            }
        }
        let mode = p.engine_settings.mysql.sql_mode.trim();
        if !mode.is_empty() {
            out.push(format!("SET SESSION sql_mode = {}", quote(mode)));
        }
        out
    }

    /// Read-only, and autocommit off for confirm-commits connections.
    fn safety_statements(&self, p: &ConnectionProfile) -> Vec<String> {
        let mut out = Vec::new();
        if p.read_only {
            out.push("SET SESSION TRANSACTION READ ONLY".into());
        }
        if p.confirms_commits() {
            out.push("SET SESSION autocommit = 0".into());
        }
        out
    }

    /// MariaDB before 11.1 names the read-only variable `tx_read_only`.
    fn safety_checks(&self, p: &ConnectionProfile, version: &str) -> Vec<SafetyCheck> {
        let mut out = Vec::new();
        if p.read_only {
            out.push(SafetyCheck {
                sql: if mariadb_before_11_1(version) {
                    "SELECT @@session.tx_read_only"
                } else {
                    "SELECT @@session.transaction_read_only"
                },
                expect: "1",
                restore: "SET SESSION TRANSACTION READ ONLY",
                detail: crate::safety::READ_ONLY_NOT_SET,
            });
        }
        if p.confirms_commits() {
            out.push(SafetyCheck {
                sql: "SELECT @@session.autocommit",
                expect: "0",
                restore: "SET SESSION autocommit = 0",
                detail: crate::safety::AUTOCOMMIT_NOT_OFF,
            });
        }
        out
    }

    fn explain_sql(&self, stmt: &str, analyze: bool, mariadb: bool) -> Option<String> {
        Some(match (analyze, mariadb) {
            (false, _) => format!("EXPLAIN FORMAT=JSON {stmt}"),
            (true, true) => format!("ANALYZE FORMAT=JSON {stmt}"),
            (true, false) => format!("EXPLAIN ANALYZE {stmt}"),
        })
    }

    fn parse_plan(&self, raw: &str, analyze: bool, mariadb: bool) -> anyhow::Result<Plan> {
        if analyze && !mariadb { super::plan::parse_mysql_tree(raw) } else { super::plan::parse_mysql_json(raw, analyze) }
    }
}

/// MariaDB's `SET STATEMENT var = value[, …] FOR <statement>` runs what
/// follows `FOR`, which is what there is to judge. `None`: not such a
/// statement. `Some(None)`: one, with no statement to be found.
pub(crate) fn set_statement_body(stmt: &str) -> Option<Option<&str>> {
    let tokens: Vec<_> = sql::lex(stmt, &LEX)
        .into_iter()
        .filter(|t| !matches!(t.kind, sql::TokenKind::Whitespace | sql::TokenKind::Comment))
        .collect();
    let is = |i: usize, word: &str| tokens.get(i).is_some_and(|t| stmt[t.start..t.end].eq_ignore_ascii_case(word));
    if !(is(0, "SET") && is(1, "STATEMENT")) {
        return None;
    }
    let mut depth = 0i32;
    for (i, t) in tokens.iter().enumerate().skip(2) {
        match &stmt[t.start..t.end] {
            "(" => depth += 1,
            ")" => depth -= 1,
            _ if depth == 0 && is(i, "FOR") => {
                let body = stmt[t.end..].trim();
                return Some((!body.is_empty()).then_some(body));
            }
            _ => {}
        }
    }
    Some(None)
}

/// The statement `stmt` runs: itself, or what a `SET STATEMENT … FOR` wraps
/// (`None` when that can't be found).
pub(crate) fn run_by(stmt: &str) -> Option<&str> {
    let mut run = stmt;
    loop {
        match set_statement_body(run) {
            None => return Some(run),
            Some(body) => run = body?,
        }
    }
}

/// Whether `stmt`, one of MySQL's committing list, commits nothing on
/// MariaDB: `CHANGE MASTER`, `START SLAVE`, `CACHE INDEX`, `LOAD INDEX`.
pub(crate) fn commits_nothing_on_mariadb(stmt: &str) -> bool {
    let w = words(stmt, Engine::MySql);
    let at = |i: usize| w.get(i).map(String::as_str).unwrap_or("");
    matches!((at(0), at(1)), ("CHANGE", "MASTER") | ("START", "SLAVE" | "REPLICA") | ("CACHE" | "LOAD", "INDEX"))
}

/// The verb of a statement that changes the server at once, outside any
/// transaction and without ending the open one: `SET GLOBAL`, `SET
/// PERSIST`, `RESET PERSIST`, `KILL`, `SHUTDOWN`, `RESTART`.
fn at_once_without_commit(stmt: &str) -> Option<&'static str> {
    let all = lexemes(run_by(stmt)?, Engine::MySql);
    let text = |i: usize| all.get(i).map(|l| l.text.as_str()).unwrap_or("");
    match text(0) {
        "KILL" => Some("KILL"),
        "SHUTDOWN" => Some("SHUTDOWN"),
        "RESTART" => Some("RESTART"),
        "RESET" if text(1) == "PERSIST" => Some("RESET PERSIST"),
        // Commits nothing, and no rollback brings the logs back.
        "PURGE" if matches!(text(1), "BINARY" | "MASTER") => Some("PURGE BINARY LOGS"),
        "SET" => match server_wide_set(&all) {
            Some("PERSIST" | "PERSIST_ONLY") => Some("SET PERSIST"),
            Some("GLOBAL") => Some("SET GLOBAL"),
            _ => None,
        },
        _ => None,
    }
}

/// Which of `GLOBAL`, `PERSIST`, `PERSIST_ONLY` or `PASSWORD` a `SET` assigns
/// to: what each assignment names, up to its `=` (reading a global value into
/// a variable changes nothing).
fn server_wide_set(all: &[Lexeme]) -> Option<&str> {
    let (mut naming, mut depth) = (true, 0i32);
    for l in all.iter().skip(1) {
        match l.text.as_str() {
            "(" => depth += 1,
            ")" => depth -= 1,
            "," if depth == 0 => naming = true,
            t if l.kind == sql::TokenKind::Operator && t.contains('=') => naming = false,
            _ => {}
        }
        let name = l.text.trim_start_matches('@');
        if naming && matches!(name, "GLOBAL" | "PERSIST" | "PERSIST_ONLY" | "PASSWORD") {
            return Some(name);
        }
    }
    None
}

/// Whether `stmt` may leave the session with another `sql_mode`: a `SET` that
/// names it, or a prepared statement, whose text isn't seen. (A stored
/// program's own `SET` of it is undone when it returns.)
pub(crate) fn may_set_sql_mode(stmt: &str) -> bool {
    let all = lexemes(stmt, Engine::MySql);
    all.first().is_some_and(|l| l.text == "EXECUTE") || all.iter().any(|l| l.text == "SQL_MODE" || l.text == "@@SQL_MODE")
}

/// Whether a `SET`, `RESET`, `START` or `STOP` changes the server itself or
/// its replication, not only this session: `SET GLOBAL`, `SET PERSIST`, `SET
/// PASSWORD`, `RESET MASTER`, `RESET REPLICA`, `START REPLICA`.
fn changes_the_server(stmt: &str) -> bool {
    let all = lexemes(stmt, Engine::MySql);
    let text = |i: usize| all.get(i).map(|l| l.text.as_str()).unwrap_or("");
    match text(0) {
        "RESET" => matches!(text(1), "MASTER" | "REPLICA" | "SLAVE" | "BINARY"),
        "START" | "STOP" => matches!(text(1), "REPLICA" | "SLAVE" | "GROUP_REPLICATION"),
        // An account's default roles: no setting of this session, so never
        // replayed after a reconnect, and a write.
        "SET" => server_wide_set(&all).is_some() || (text(1) == "DEFAULT" && text(2) == "ROLE"),
        _ => false,
    }
}

/// Whether a server of this version (as `ServerInfo` words it) is MySQL or
/// MariaDB itself, whose `READ ONLY` transaction refuses writes. Another that
/// speaks the protocol may accept the words and ignore them (TiDB can be set
/// so), and names itself after the number (`8.0.11-TiDB-v7.5.0`). A version
/// not known is not one of the two.
pub(crate) fn keeps_read_only(version: &str) -> bool {
    if version.starts_with("MariaDB ") {
        return true;
    }
    let Some(version) = version.strip_prefix("MySQL ") else { return false };
    let (number, suffix) = version.split_once('-').unwrap_or((version, ""));
    // What MySQL's own builds and packagers add: a build number (Percona,
    // Ubuntu) or one of these.
    const OWN: [&str; 6] = ["log", "debug", "cluster", "commercial", "google", "azure"];
    number.split('.').count() == 3
        && number.split('.').all(|n| n.parse::<u32>().is_ok())
        && suffix.split('-').all(|part| part.is_empty() || part.starts_with(|c: char| c.is_ascii_digit()) || OWN.contains(&part))
}

/// Whether `stmt` calls `SLEEP`, which answers `1` without an error when the
/// statement is interrupted.
pub(crate) fn calls_sleep(stmt: &str) -> bool {
    lexemes(stmt, Engine::MySql).windows(2).any(|w| w[0].text == "SLEEP" && w[1].text == "(")
}

/// What a `SET` does to the session's autocommit: `None` when it assigns no
/// session `autocommit`; `Some(Some(on))` for a literal value (`1`, `ON`,
/// `TRUE` / `0`, `OFF`, `FALSE`); `Some(None)` for another value (`DEFAULT`,
/// a variable, an expression), which only the server knows. Reads every
/// assignment of a multi-assignment SET: `autocommit`, `SESSION` /
/// `LOCAL autocommit`, `@@autocommit`, `@@session.` / `@@local.autocommit`
/// (a `GLOBAL` / `PERSIST` one leaves the session alone; a scope keyword
/// holds for the assignments after it). The last assignment wins.
pub(crate) fn autocommit_set(stmt: &str) -> Option<Option<bool>> {
    let lx = lexemes(stmt, Engine::MySql);
    if lx.first().map(|l| l.text.as_str()) != Some("SET") {
        return None;
    }
    // Assignments, split at top-level commas.
    let mut parts: Vec<Vec<&crate::safety::Lexeme>> = vec![Vec::new()];
    let mut depth = 0i32;
    for l in &lx[1..] {
        match l.text.as_str() {
            "(" => depth += 1,
            ")" => depth -= 1,
            "," if depth == 0 => {
                parts.push(Vec::new());
                continue;
            }
            _ => {}
        }
        parts.last_mut().expect("a part").push(l);
    }
    let mut session_scope = true;
    let mut found = None;
    for part in parts {
        let mut toks: &[&crate::safety::Lexeme] = &part;
        match toks.first().map(|l| l.text.as_str()) {
            Some("GLOBAL" | "PERSIST" | "PERSIST_ONLY") => {
                session_scope = false;
                toks = &toks[1..];
            }
            Some("SESSION" | "LOCAL") => {
                session_scope = true;
                toks = &toks[1..];
            }
            _ => {}
        }
        // The target up to `=` / `:=`, glued (`@@SESSION.AUTOCOMMIT`).
        let Some(eq) = toks.iter().position(|l| matches!(l.text.as_str(), "=" | ":=")) else { continue };
        let target: String = toks[..eq].iter().map(|l| l.text.trim_end_matches(':')).collect();
        let session = match target.as_str() {
            "AUTOCOMMIT" => session_scope,
            "@@AUTOCOMMIT" | "@@SESSION.AUTOCOMMIT" | "@@LOCAL.AUTOCOMMIT" => true,
            _ => continue,
        };
        if !session {
            continue;
        }
        let value: Vec<&str> = toks[eq + 1..].iter().map(|l| l.text.as_str()).collect();
        found = Some(match value[..] {
            ["1" | "ON" | "TRUE"] => Some(true),
            ["0" | "OFF" | "FALSE"] => Some(false),
            _ => None,
        });
    }
    found
}
