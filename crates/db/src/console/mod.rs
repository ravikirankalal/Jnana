//! Engine-aware console behaviour for the terminal tab (phase 6): what
//! psql, the mysql/mariadb client and SQL*Plus/SQLcl do between the user's
//! keystrokes and the server, implemented by Jnana. No UI, and no file I/O:
//! file commands come back as [`FileOp`]s for the terminal to perform.
//!
//! - [`Console::completeness`]: whether Enter runs the input (a terminator,
//!   `\g`, `\G`, `/` on Oracle, the MySQL `delimiter`) or adds a line.
//! - [`Console::parse`]: the input as [`Step`]s, with substitution applied
//!   (psql `:var`, SQL*Plus `&var` and declared bind variables).
//! - [`Console::format`]: a result as the engine's client prints it (psql
//!   aligned and `\x`, mysql tables and `\G`, SQL*Plus columns).
//! - [`describe`], [`copy_in`], [`copy_out`], [`server_output`]: the
//!   commands that read the catalog or move data, run on the terminal's
//!   own session ([`crate::Connection::open_terminal`]).
//!
//! Programs are never started: `\!`, `system`, `HOST`, `!`, `$`, piped
//! output, `\copy … program` and `pager` are [`Step::Refused`]. A client
//! command Jnana does not implement is [`Step::Unsupported`], never sent to
//! the server as SQL.

mod data;
mod ending;
mod format;
pub(crate) mod limit;
mod lines;
mod my;
mod nls;
mod ora;
mod pg;
mod run;
mod scan;
mod settings;
mod terminal;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use crate::{Engine, ErrorKind, Outcome, ResultSet, StatementResult};

pub use data::{DataFormat, DataKind, Header, parse_records, write_records};
pub use run::{AfterLoad, Copied, after_failed_load, copy_in, copy_out, describe, server_output};
pub use settings::{ConsoleDefaults, ConsoleState, SettingGroup, SettingInfo, SettingValue, TerminalDefaults, COLOUR_RESULTS_COMMAND};
pub use terminal::TerminalSession;
pub(crate) use format::compiled_with_errors;
pub(crate) use my::statements as mysql_statements;
pub(crate) use ora::is_plsql;
/// Said for a script that ends inside a block: none of it is sent.
const UNCLOSED: &str = "Not sent: the script ends inside a block or a bracket that isn’t closed.";
pub use ora::sqlplus_command;
pub(crate) use settings::nls_setting;
pub(crate) use terminal::terminal_setup_on;
pub use format::{ColumnFormat, Expanded, Formatter, LineStyle, PgFormat, Settings, SqlFormat};
pub use lines::{CellKind, CellSpan, DRAWN_CHARS, DRAWN_LINES, FormattedLine, LineRole, drawn_value};

// ---------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------

/// What the prompt shows besides the console's own state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PromptState {
    /// PostgreSQL: the database; MariaDB/MySQL: the current database
    /// (`None` shows `(none)`). Not used by Oracle.
    pub database: Option<String>,
    pub user: String,
    /// A transaction is open on the terminal's session.
    pub in_txn: bool,
    /// PostgreSQL: the user is a superuser (`#` instead of `>`).
    pub superuser: bool,
}

/// Whether Enter runs the input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Completeness {
    /// Run it (also for empty input, which parses to no steps).
    Complete,
    /// Enter adds a line: no terminator yet, or inside a string, comment,
    /// parentheses (psql) or PL/SQL block (Oracle).
    NeedMore,
}

/// One thing to do for the input, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// A statement for the server (through the Production gate), without
    /// its terminator. `expanded`: `\gx`, `\G`. `output`: psql `\g file`
    /// writes this result to the file instead of the block.
    Sql { text: String, expanded: bool, output: Option<PathBuf> },
    /// Read the catalog or the session: run with [`describe`].
    Meta(Meta),
    /// The terminal performs it; text it reads goes back through
    /// [`Console::parse_script`] (Execute) or into the prompt (LoadStatement).
    File(FileOp),
    /// `\e`, `EDIT`, `edit`: open this statement in a query tab on the connection.
    Edit { text: String },
    /// psql: text typed before a meta-command stays in the query buffer;
    /// put it back in the prompt.
    Input(String),
    /// Text to show: `\echo`, `PROMPT`, a setting's confirmation, help.
    Output(String),
    /// A client-side error; nothing was sent.
    Error(String),
    /// psql `\watch`: run `text` every `every` until cancelled.
    Watch { text: String, every: Duration, expanded: bool },
    /// `\q`, `quit`, `EXIT`: close the terminal tab.
    Quit,
    /// Not run. Shown as "Not run: {why}", then `instead` (a sentence) when
    /// there is one, else "Nothing was sent to {connection}."
    Refused { command: String, why: String, instead: String },
    /// A client command Jnana's terminal doesn't implement; never sent as SQL.
    /// Shown as [`unsupported_message`].
    Unsupported { command: String },
}

/// A command that reads the catalog or the session (see [`describe`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Meta {
    /// psql `\d name`, SQL*Plus `DESCRIBE name`.
    Describe { name: String, verbose: bool },
    /// psql `\d`, `\dt`, `\dv`, `\df`, `\dn`, `\du`, `\l` (with `+`: verbose).
    List { kind: ListKind, pattern: Option<String>, verbose: bool },
    /// mysql `status`.
    Status,
    /// mysql `warnings`: the last statement's warnings (empty when none).
    Warnings,
    /// mysql: what the step returned after its result, each printed on its
    /// own ([`crate::UserSession::take_more_results`]): a CALL's further
    /// result sets and closing `Query OK`, the rest of a delimited group up
    /// to its first error. Empty when there is none.
    MoreResults,
    /// SQL*Plus `SHOW USER`.
    ShowUser,
    /// SQL*Plus `SHOW ERRORS [type name]`: the named object, else the last
    /// one this console created.
    ShowErrors { object: Option<(String, String)> },
    /// What the server printed for the statement, shown above its result:
    /// Oracle's DBMS_OUTPUT, PostgreSQL's notices. Read it with
    /// [`server_output`] and hand the lines to [`Console::server_output`].
    ServerOutput,
}

/// What a psql list command lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListKind {
    /// `\d`: tables, views, materialized views, sequences, foreign tables.
    Relations,
    Tables,
    Views,
    Functions,
    Schemas,
    Roles,
    Databases,
}

/// A file command; the terminal does the I/O. Relative paths are as typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileOp {
    /// `\i`, `\ir`, `source`, `\.`, `@`, `@@`, `START`. `relative`: the
    /// client resolves the path from the folder of the file being run
    /// (`\ir`, `@@`).
    Execute { path: PathBuf, relative: bool },
    /// `\e file`, `GET file`: load the file's statements into the prompt.
    LoadStatement { path: PathBuf },
    /// `\copy … from`, `LOAD DATA LOCAL INFILE`, SQLcl `LOAD`: read the
    /// file and pass its text to [`copy_in`].
    ReadData { path: PathBuf, table: String, columns: Vec<String>, format: DataFormat },
    /// `\o file`, `tee file`, `SPOOL file` (`None`: `\o`, `notee`,
    /// `SPOOL OFF`): results also go to the file from now on.
    WriteOutput { path: Option<PathBuf>, append: bool },
    /// `\w file`, `SAVE file`.
    WriteStatement { path: PathBuf, text: String, append: bool },
    /// `\copy (query) to file`: run [`copy_out`] into the file (`None`:
    /// `to stdout`, into the block).
    WriteData { query: String, path: Option<PathBuf>, format: DataFormat },
}

/// What happens after a statement failed (SQL*Plus `WHENEVER SQLERROR`,
/// psql `ON_ERROR_STOP`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum OnError {
    #[default]
    Continue,
    /// Stop the script (and any steps left); end the transaction as asked.
    Stop { then: Option<EndTxn> },
}

/// Whether `sql` creates a program (procedure, function, trigger, event,
/// package, type). When one fails, what was pasted after it is not sent: a
/// body read wrongly would otherwise run piece by piece.
pub fn creates_program(sql: &str) -> bool {
    use crate::sql::TokenKind::{Function, Ident, Keyword, Type};
    // Words alone: `DEFINER = `root`@`%`` stands before the kind.
    let mut words = crate::sql::lex(sql, &crate::sql::LexRules::STANDARD)
        .into_iter()
        .filter(|t| matches!(t.kind, Keyword | Ident | Type | Function))
        .map(|t| sql[t.start..t.end].to_ascii_uppercase());
    if words.next().is_none_or(|w| w != "CREATE") {
        return false;
    }
    words
        .take(12)
        .find_map(|w| match w.as_str() {
            "PROCEDURE" | "FUNCTION" | "TRIGGER" | "EVENT" | "PACKAGE" | "TYPE" => Some(true),
            "TABLE" | "VIEW" | "INDEX" | "DATABASE" | "SCHEMA" | "USER" | "ROLE" | "SEQUENCE" => Some(false),
            _ => None,
        })
        .unwrap_or(false)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum EndTxn {
    Commit,
    Rollback,
}

/// "`<command>` isn't supported in Jnana's terminal yet".
pub fn unsupported_message(command: &str) -> String {
    if sets_prompt(command) {
        return OWN_PROMPT.into();
    }
    if command == "\\set AUTOCOMMIT on" {
        return AUTOCOMMIT_ON.into();
    }
    format!("{command} isn't supported in Jnana's terminal yet")
}

/// [`unsupported_message`] for a prompt-setting command (the terminal adds
/// the full stop, as for the others).
pub const OWN_PROMPT: &str = "Jnana's terminal uses its own prompt";

/// [`unsupported_message`] for psql's `\set AUTOCOMMIT on`: there is no
/// autocommit in Jnana, every write waits for COMMIT.
pub const AUTOCOMMIT_ON: &str =
    "\\set AUTOCOMMIT on isn't supported in Jnana's terminal: every write waits for COMMIT";

/// psql `\set PROMPT1|2|3`, SQL*Plus `SET SQLPROMPT`, mysql `prompt` / `\R`
/// (as [`Step::Unsupported`] names them).
pub fn sets_prompt(command: &str) -> bool {
    matches!(command, "\\set PROMPT1" | "\\set PROMPT2" | "\\set PROMPT3" | "SET SQLPROMPT" | "prompt")
}

/// A statement that reads or writes files, or runs a program, on the
/// database server: it goes through as SQL, with this warning on
/// Production (decision 10).
pub fn server_side_file(engine: Engine, sql: &str) -> Option<&'static str> {
    let up = scan::squash_upper(sql);
    match engine {
        Engine::Postgres if up.starts_with("COPY ") && up.contains(" PROGRAM ") => {
            Some("COPY … PROGRAM runs a program on the database server.")
        }
        Engine::Postgres if up.starts_with("COPY ") && (up.contains(" TO '") || up.contains(" FROM '")) => {
            Some("COPY with a file name reads or writes a file on the database server.")
        }
        Engine::MySql if up.contains(" INTO OUTFILE ") || up.contains(" INTO DUMPFILE ") => {
            Some("INTO OUTFILE writes a file on the database server.")
        }
        Engine::MySql if up.starts_with("LOAD DATA INFILE") || up.starts_with("LOAD DATA LOW_PRIORITY INFILE") => {
            Some("LOAD DATA INFILE reads a file on the database server.")
        }
        Engine::Oracle if up.contains("UTL_FILE.") || up.contains("DBMS_SCHEDULER.CREATE_JOB") => {
            Some("This block may read or write files, or run programs, on the database server.")
        }
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// The console
// ---------------------------------------------------------------------------

/// An Oracle bind variable (`VARIABLE name type`).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct BindVar {
    /// As declared, upper case: `NUMBER`, `VARCHAR2(30)`, `CLOB`…
    pub kind: String,
    pub value: Option<String>,
}

impl BindVar {
    fn numeric(&self) -> bool {
        let k = self.kind.as_str();
        k.starts_with("NUMBER") || k.starts_with("BINARY_") || k == "BOOLEAN"
    }
}

/// One per terminal tab: the client's settings (`\x`, `\timing`, `\pset`,
/// SERVEROUTPUT, LINESIZE…), variables and DEFINEs, the Oracle buffer, the
/// MySQL delimiter.
#[derive(Debug, Clone)]
pub struct Console {
    engine: Engine,
    /// MySQL: the server is MariaDB (the prompt, timings).
    mariadb: bool,
    pub(crate) settings: Settings,
    /// psql `\set` variables; SQL*Plus DEFINEs (upper-case names).
    vars: BTreeMap<String, String>,
    /// SQL*Plus `VARIABLE`s (upper-case names).
    binds: BTreeMap<String, BindVar>,
    /// The last statement sent: psql `\g` and `\watch` on an empty buffer,
    /// SQL*Plus `/`, `SAVE`, `EDIT`.
    last: Option<String>,
    /// MySQL `delimiter`.
    delimiter: String,
    /// PostgreSQL: a statement failed inside the open transaction; the
    /// server ignores everything until it ends (`=!>`).
    failed: bool,
    on_error: OnError,
    /// The next DBMS_OUTPUT read carries bind variable values.
    binds_pending: bool,
    /// SQL*Plus: the last PL/SQL unit created (`SHOW ERRORS`): type, name.
    created: Option<(String, String)>,
    /// mysql `warnings`.
    warnings: bool,
    /// Where output also goes now: SQL*Plus `SPOOL`, psql `\o`, mysql `tee`.
    spool: Option<PathBuf>,
    /// What this terminal started with ([`Console::new_with`]): the
    /// settings list's defaults.
    defaults: ConsoleDefaults,
    /// Statements substitution changed, not run yet: (sent, what the
    /// "Ran as" line shows).
    ran_as: Vec<(String, String)>,
    /// The "Ran as" line for the result [`Console::observe`] took last:
    /// (its statement, the line's text).
    shown_ran_as: Option<(String, String)>,
    /// Statements the console wrapped (bind variables, EXEC): (sent, as
    /// typed). See [`Console::typed_for`].
    typed: Vec<(String, String)>,
    /// Oracle: WHENEVER SQLERROR EXIT stopped the input; the ROLLBACK the
    /// terminal sends next says so (decision 15).
    exit_pending: bool,
    exit_notice: bool,
}

/// The block's line after WHENEVER SQLERROR EXIT stopped it (decision 15).
pub const EXIT_ROLLED_BACK: &str = "Stopped: WHENEVER SQLERROR EXIT. Rolled back; nothing was committed.";

/// Pending statements the console remembers at most (`ran_as`, `typed`).
const REMEMBERED: usize = 64;

fn remember(list: &mut Vec<(String, String)>, sent: &str, other: &str) {
    if list.len() >= REMEMBERED {
        list.remove(0);
    }
    list.push((sent.to_string(), other.to_string()));
}

impl Console {
    pub fn new(engine: Engine) -> Self {
        let mut vars = BTreeMap::new();
        if engine == Engine::Oracle {
            vars.insert("_EDITOR".to_string(), "query tab".to_string());
        }
        Self {
            engine,
            mariadb: true,
            settings: Settings::new(engine),
            vars,
            binds: BTreeMap::new(),
            last: None,
            delimiter: ";".into(),
            failed: false,
            on_error: OnError::Continue,
            binds_pending: false,
            created: None,
            warnings: false,
            spool: None,
            defaults: ConsoleDefaults::native(engine),
            ran_as: Vec::new(),
            shown_ran_as: None,
            typed: Vec::new(),
            exit_pending: false,
            exit_notice: false,
        }
    }

    /// `sent` (substitution applied) gets a "Ran as: {shown}" line above
    /// its result.
    pub(crate) fn note_ran_as(&mut self, sent: &str, shown: &str) {
        remember(&mut self.ran_as, sent, shown);
    }

    /// `sent` is a wrapper the console wrote for `typed`.
    pub(crate) fn note_typed(&mut self, sent: &str, typed: &str) {
        remember(&mut self.typed, sent, typed);
    }

    /// What the user typed for `sent` (a step's text), when the console
    /// wrapped it (SQL*Plus bind variables, `EXEC`): pass it to
    /// [`UserSession::start_console_typed`](crate::UserSession::start_console_typed)
    /// so the transaction and History list the statement as typed.
    pub fn typed_for(&self, sent: &str) -> Option<&str> {
        self.typed.iter().rev().find(|(s, _)| s == sent).map(|(_, t)| t.as_str())
    }

    /// Whether the output file (`\o`, `tee`, `SPOOL`) gets each block's
    /// prompt and input before its output: mysql's tee and SQL*Plus's
    /// SPOOL do; psql's `\o` writes query output only.
    pub fn spool_echoes(&self) -> bool {
        self.engine != Engine::Postgres
    }

    /// Takes the server's version string (MariaDB or MySQL: the prompt and
    /// timing format follow it).
    pub fn set_server_version(&mut self, version: &str) {
        self.mariadb = version.to_ascii_lowercase().contains("mariadb");
    }

    /// The terminal's width in characters (psql `\x auto`).
    pub fn set_width(&mut self, columns: usize) {
        self.settings.width = Some(columns.max(20));
    }

    pub fn engine(&self) -> Engine {
        self.engine
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// The formatting settings now, for [`describe`] (which runs off the
    /// console).
    pub fn formatter(&self) -> Formatter {
        Formatter { engine: self.engine, mariadb: self.mariadb, settings: self.settings.clone() }
    }

    /// PostgreSQL: the open transaction failed (`=!>`).
    pub fn txn_failed(&self) -> bool {
        self.failed
    }

    /// The last statement sent.
    pub fn last_statement(&self) -> Option<&str> {
        self.last.as_deref()
    }

    /// Where output also goes now (SQL*Plus `SPOOL`, psql `\o`, mysql `tee`).
    pub fn spooling(&self) -> Option<&PathBuf> {
        self.spool.as_ref()
    }

    // -- Prompt -------------------------------------------------------------

    /// The first-line prompt, as the client prints it, without the space
    /// after it: `nfs=>`, `nfs=*>`, `nfs=!>`, `nfs=#`, `MariaDB [shop]>`,
    /// `mysql>`, `SQL>`.
    pub fn prompt(&self, s: &PromptState) -> String {
        match self.engine {
            Engine::Postgres => {
                let db = s.database.as_deref().unwrap_or("");
                format!("{db}={}{}", self.txn_mark(s), if s.superuser { "#" } else { ">" })
            }
            Engine::MySql if self.mariadb => format!("MariaDB [{}]>", s.database.as_deref().unwrap_or("(none)")),
            Engine::MySql => "mysql>".into(),
            Engine::Oracle => "SQL>".into(),
        }
    }

    /// The prompt of the line after `input` (which is not complete):
    /// psql `nfs->`, `nfs'>`, `nfs(>`; mysql `    ->`, `    '>`; SQL*Plus
    /// the line number (`  2`).
    pub fn continuation_prompt(&self, s: &PromptState, input: &str) -> String {
        match self.engine {
            Engine::Postgres => {
                let open = pg::scan(input, &self.vars).open;
                let r = match open {
                    scan::Open::Single => '\'',
                    scan::Open::Double => '"',
                    scan::Open::Dollar => '$',
                    scan::Open::Comment => '*',
                    scan::Open::Paren => '(',
                    _ => '-',
                };
                let db = s.database.as_deref().unwrap_or("");
                format!("{db}{r}{}{}", self.txn_mark(s), if s.superuser { "#" } else { ">" })
            }
            Engine::MySql => {
                let open = my::scan(input, &self.delimiter).open;
                match open {
                    scan::Open::Single => "    '>".into(),
                    scan::Open::Double => "    \">".into(),
                    scan::Open::Backtick => "    `>".into(),
                    scan::Open::Comment => "   /*>".into(),
                    _ => "    ->".into(),
                }
            }
            Engine::Oracle => {
                let lines = ora::buffer_lines(input);
                format!("{:>3}", lines + 1)
            }
        }
    }

    fn txn_mark(&self, s: &PromptState) -> &'static str {
        match (s.in_txn, self.failed) {
            (true, true) => "!",
            (true, false) => "*",
            _ => "",
        }
    }

    // -- Completeness and parsing --------------------------------------------

    /// Whether Enter runs `input` (see [`Completeness`]).
    pub fn completeness(&self, input: &str) -> Completeness {
        let done = match self.engine {
            Engine::Postgres => {
                let s = pg::scan(input, &self.vars);
                s.open == scan::Open::None && s.rest.trim().is_empty()
            }
            Engine::MySql => {
                let s = my::scan(input, &self.delimiter);
                s.open == scan::Open::None && s.rest.trim().is_empty()
            }
            Engine::Oracle => ora::scan(input).rest.trim().is_empty(),
        };
        if done { Completeness::Complete } else { Completeness::NeedMore }
    }

    /// The steps for `input` typed at the prompt. A statement left without
    /// its terminator comes back as [`Step::Input`] (psql, mysql) or stays
    /// in the SQL*Plus buffer.
    pub fn parse(&mut self, input: &str) -> Vec<Step> {
        self.parse_as(input, false)
    }

    /// The steps for a script file's text (`\i`, `source`, `@`): a last
    /// statement without a terminator runs at the end of the file, as psql
    /// and mysql run it; SQL*Plus keeps it in the buffer.
    pub fn parse_script(&mut self, text: &str) -> Vec<Step> {
        self.parse_as(text, true)
    }

    fn parse_as(&mut self, input: &str, script: bool) -> Vec<Step> {
        // mysql startup options have no typed command: the settings write
        // a comment line ([`Console::command_for`]) that sets them here.
        if self.engine == Engine::MySql && settings::apply_startup_comment(self, input) {
            return Vec::new();
        }
        let mut steps = match self.engine {
            Engine::Postgres => pg::parse(self, input, script),
            Engine::MySql => my::parse(self, input, script),
            Engine::Oracle => ora::parse(self, input, script),
        };
        for s in &steps {
            if let Step::Sql { text, .. } | Step::Watch { text, .. } = s
                && !text.is_empty()
            {
                if self.engine == Engine::Oracle {
                    // The SQL*Plus buffer keeps the statement as typed (ora.rs).
                    self.created = ora::created_unit(text).or(self.created.take());
                } else {
                    self.last = Some(text.clone());
                }
            }
        }
        // SHOW ERRORS without an object: the unit created last.
        for s in &mut steps {
            if let Step::Meta(Meta::ShowErrors { object }) = s
                && object.is_none()
            {
                *object = self.created.clone();
            }
            // Where output also goes (`\o`, `tee`, `SPOOL`): a setting.
            if let Step::File(FileOp::WriteOutput { path, .. }) = s {
                self.spool = path.clone();
            }
        }
        steps
    }

    // -- After a statement --------------------------------------------------

    /// What to read after `sql` ran, before showing its result: mysql
    /// warnings (when `warnings` is on), Oracle DBMS_OUTPUT (SERVEROUTPUT
    /// on, or bind variables to read back).
    pub fn follow_up(&self, sql: &str) -> Vec<Meta> {
        match self.engine {
            Engine::MySql => {
                let mut metas = Vec::new();
                // A CALL (EXECUTE of one) or a group (`a; b //`) may return
                // more than its first result.
                let first = scan::squash_upper(sql);
                let first = first.split(' ').next().unwrap_or("");
                if matches!(first, "CALL" | "EXECUTE") || sql.contains(';') {
                    metas.push(Meta::MoreResults);
                }
                if self.warnings {
                    metas.push(Meta::Warnings);
                }
                metas
            }
            Engine::Oracle if self.settings.serveroutput || self.binds_pending || ora::is_plsql(sql) => {
                let mut metas = vec![Meta::ServerOutput];
                // A block or a CALL may return result sets of its own
                // (DBMS_SQL.RETURN_RESULT).
                if ora::is_plsql(sql) || scan::squash_upper(sql).starts_with("CALL ") {
                    metas.push(Meta::MoreResults);
                }
                metas
            }
            // The statement's notices, above its result (or its error), as
            // psql prints them before the command tag. Read from memory.
            Engine::Postgres => vec![Meta::ServerOutput],
            Engine::Oracle => Vec::new(),
        }
    }

    /// Takes what [`server_output`] read, and returns the text to show
    /// above the result. Oracle: bind variable values are kept; the rest
    /// shows when SERVEROUTPUT is on and there is any. PostgreSQL: the
    /// notices, always.
    pub fn server_output(&mut self, lines: Vec<String>) -> Option<String> {
        // PostgreSQL's notices always show, as in psql.
        if self.engine != Engine::Oracle {
            return (!lines.is_empty()).then(|| lines.join("\n"));
        }
        let mut shown = Vec::new();
        for l in lines {
            if let Some(rest) = l.strip_prefix(ora::BIND_MARK) {
                if let Some((name, value)) = rest.split_once(ora::BIND_VALUE) {
                    if let Some(b) = self.binds.get_mut(name) {
                        b.value = Some(value.to_string());
                    }
                } else if let Some(name) = rest.strip_suffix(ora::BIND_NULL)
                    && let Some(b) = self.binds.get_mut(name)
                {
                    b.value = None;
                }
                continue;
            }
            shown.push(l);
        }
        self.binds_pending = false;
        (self.settings.serveroutput && !shown.is_empty()).then(|| shown.join("\n"))
    }

    /// The ROLLBACK of `WHENEVER SQLERROR EXIT` isn't sent after the
    /// statement last observed, so a later one of the user's isn't taken for
    /// it.
    pub fn exit_sends_nothing(&mut self) {
        self.exit_pending = false;
    }

    /// PostgreSQL: whether the open transaction has failed, as the session
    /// says after the statement last observed. Its word outranks the guess
    /// from an error: Jnana may have gone back to a savepoint of its own.
    pub fn transaction_failed(&mut self, failed: bool) {
        if self.engine == Engine::Postgres {
            self.failed = failed;
        }
    }

    /// Takes a statement's result: the PostgreSQL failed-transaction state
    /// (`in_txn`: a transaction is open after it), and what to do next
    /// when it failed.
    pub fn observe(&mut self, result: &StatementResult, in_txn: bool) -> OnError {
        let failed = matches!(result.outcome, Outcome::Error(_) | Outcome::Unknown(_));
        // The "Ran as" line of this result, if substitution wrote it.
        self.shown_ran_as = self
            .ran_as
            .iter()
            .position(|(sent, _)| *sent == result.sql)
            .map(|i| self.ran_as.remove(i));
        self.typed.retain(|(sent, _)| *sent != result.sql);
        // The ROLLBACK after WHENEVER SQLERROR EXIT says the input stopped.
        let exiting = std::mem::take(&mut self.exit_pending);
        self.exit_notice = exiting && !failed && scan::squash_upper(&result.sql) == "ROLLBACK";
        if self.engine == Engine::Postgres {
            let up = scan::squash_upper(&result.sql);
            if !in_txn {
                self.failed = false;
            } else if failed {
                self.failed = true;
            } else if up.starts_with("ROLLBACK TO") {
                self.failed = false;
            }
        }
        if !failed {
            // The session's NLS formats, kept for the settings and for a
            // reconnect (the db layer re-sends them).
            if self.engine == Engine::Oracle
                && let Some((param, value)) = settings::nls_setting(&result.sql)
            {
                match param {
                    "NLS_DATE_FORMAT" => self.settings.nls_date_format = value,
                    "NLS_TIMESTAMP_TZ_FORMAT" => self.settings.nls_timestamp_tz_format = value,
                    _ => self.settings.nls_timestamp_format = value,
                }
            }
            return OnError::Continue;
        }
        // What wasn't sent ends the input, and Jnana sends nothing of its own
        // after it: the rest was written for a run that had it.
        if matches!(result.error_kind, Some(ErrorKind::Refused | ErrorKind::SessionLost)) {
            return OnError::Stop { then: None };
        }
        match self.engine {
            Engine::Postgres if self.vars.get("ON_ERROR_STOP").is_some_and(|v| truthy(v)) => OnError::Stop { then: None },
            Engine::MySql if self.settings.abort_source_on_error => OnError::Stop { then: None },
            // Decision 15: WHENEVER SQLERROR EXIT stops and rolls back, and
            // never commits, even with EXIT COMMIT; the terminal stays open.
            Engine::Oracle if matches!(self.on_error, OnError::Stop { .. }) => {
                self.exit_pending = true;
                OnError::Stop { then: Some(EndTxn::Rollback) }
            }
            _ => self.on_error,
        }
    }

    /// The transaction ended outside the console (Commit or Roll back on
    /// the tab): the failed state goes with it.
    pub fn txn_ended(&mut self) {
        self.failed = false;
    }

    // -- Formatting ----------------------------------------------------------

    /// `result` as the engine's client prints it. `expanded`: this
    /// statement asked for vertical output (`\gx`, `\G`).
    /// It is [`Console::format_lines`]' text, joined with `\n`.
    pub fn format(&self, result: &StatementResult, expanded: bool) -> String {
        lines::join(&self.format_lines(result, expanded))
    }

    /// [`Console::format`] line by line, with what each part of a line is
    /// (headings, rules, NULLs, values by their column's kind), for the
    /// terminal's colours.
    pub fn format_lines(&self, result: &StatementResult, expanded: bool) -> Vec<FormattedLine> {
        self.lines_by(self.formatter(), result, expanded)
    }

    /// [`Self::format_lines`] printed by `formatter`.
    fn lines_by(&self, formatter: Formatter, result: &StatementResult, expanded: bool) -> Vec<FormattedLine> {
        let failed = matches!(result.outcome, Outcome::Error(_) | Outcome::Unknown(_));
        let out = if self.exit_notice && !failed && scan::squash_upper(&result.sql) == "ROLLBACK" {
            lines::text_lines(EXIT_ROLLED_BACK, LineRole::Other)
        } else {
            formatter.format_lines(result, expanded)
        };
        // Decision 14: substitution's "Ran as" line instead of VERIFY.
        match &self.shown_ran_as {
            Some((sent, shown)) if *sent == result.sql => {
                let shown = shown.trim().lines().collect::<Vec<_>>().join("\n        ");
                let mut ran = lines::text_lines(&format!("Ran as: {shown}"), LineRole::Other);
                if !lines::join(&out).is_empty() {
                    ran.extend(out);
                }
                ran
            }
            _ => out,
        }
    }

    /// [`Self::format_lines`] as a block draws it, when a value of the rows
    /// is not drawn as it is: the client's own print of the values through
    /// [`drawn_value`], so widths, headings and rules are those of what is
    /// drawn, and every row is there.
    /// With it, the first line that holds a cut value. The shape (`\x`, `\G`)
    /// is the one the whole values get. `None` too when no value is cut, tabs
    /// or not: a tab is swapped where its line is drawn.
    pub fn format_drawn(&self, result: &StatementResult, expanded: bool) -> Option<(Vec<FormattedLine>, usize)> {
        /// Marks a cut end until the lines are made, as wide as the "…" it
        /// stands for and as many bytes, so no "…" of the value is taken
        /// for one.
        const CUT: char = '\u{E000}';
        let Outcome::Rows(rows) = &result.outcome else { return None };
        if !rows.cells.iter().flatten().any(|v| lines::cut_value(v, CUT).1) {
            return None;
        }
        let vertical = self.formatter().prints_vertical(rows, expanded);
        let cells = rows.cells.iter().map(|v| v.as_deref().map(|v| Box::from(lines::cut_value(v, CUT).0.replace('\t', "→").as_str()))).collect();
        let short = StatementResult {
            sql: result.sql.clone(),
            outcome: Outcome::Rows(ResultSet { columns: rows.columns.clone(), cells, truncated: rows.truncated }),
            elapsed: result.elapsed,
            error_kind: result.error_kind,
            note: result.note.clone(),
            kind: result.kind,
            warnings: result.warnings,
            sent: result.sent.clone(),
        };
        let mut first = None;
        // The shape is settled above: nothing chooses it again from the cut
        // widths, which a "…" can make one column wider.
        let mut formatter = self.formatter();
        if formatter.settings.expanded == Expanded::Auto {
            formatter.settings.expanded = Expanded::Off;
        }
        formatter.settings.auto_vertical = false;
        let mut printed = self.lines_by(formatter, &short, vertical);
        for (ix, line) in printed.iter_mut().enumerate() {
            if line.text.contains(CUT) {
                line.text = line.text.replace(CUT, "…");
                first.get_or_insert(ix);
            }
        }
        Some((printed, first.unwrap_or(0)))
    }

    /// The line a finished data load prints: psql `COPY 3`, mysql `Query
    /// OK, 3 rows affected`, SQLcl's summary.
    pub fn copied(&self, rows: u64, elapsed: Duration) -> String {
        self.formatter().copied(rows, elapsed)
    }
}

/// psql's boolean words.
pub(crate) fn truthy(v: &str) -> bool {
    matches!(v.trim().to_ascii_lowercase().as_str(), "on" | "true" | "1" | "yes" | "t" | "y")
}

/// Refusal: a command that runs a program.
pub(crate) fn refuse_program(command: &str) -> Step {
    Step::Refused {
        command: command.to_string(),
        why: "Jnana's terminal runs SQL only; it never starts programs.".into(),
        instead: String::new(),
    }
}

/// Refusal: output piped to a program (`\o |`, `\g |`).
pub(crate) fn refuse_pipe(command: &str, example: &str) -> Step {
    Step::Refused {
        command: command.to_string(),
        why: format!("{command} | pipes output to a program, and this terminal never starts programs."),
        instead: format!("To keep the output, write it to a file instead: {example}"),
    }
}

/// Refusal: CONNECT (the terminal's connection is fixed).
pub(crate) fn refuse_connect(command: &str) -> Step {
    Step::Refused {
        command: command.to_string(),
        why: "this terminal's connection is fixed.".into(),
        instead: "To work on another connection, open a terminal on it.".into(),
    }
}

#[cfg(test)]
mod tests;
