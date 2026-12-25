//! A SQL*Plus command in what a query tab was asked to run on Oracle: it is
//! not SQL, so it isn't sent, nor anything after it, and that is said as a
//! failed statement is.
//!
//! Not here: which words are commands (`jnana_db::console`), the run of the
//! statements before it ([`super::run`]), the rows Activity shows
//! ([`super::not_sent`]).

use jnana_db::console::sqlplus_command;
use jnana_db::sql::{split_statements, split_with_ranges};

use super::not_sent::Unsent;
use super::run::run_text;
use super::*;

/// A SQL*Plus command a run stops at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SqlPlusStop {
    /// The file statement (0-based) it is; `None` within a selection.
    pub statement: Option<usize>,
    pub sql: String,
    /// That it wasn't sent, and why.
    pub title: String,
    /// What helps.
    pub help: String,
    /// It came first: nothing of the run was sent.
    pub first: bool,
    /// Its number (0-based) for its "Not run" row.
    number: usize,
    /// The statements after it, by number: none of them is sent.
    rest: Vec<(usize, String)>,
    /// `None` while the statements before it run; then whether the run got
    /// as far as it.
    reached: Option<bool>,
    /// Stop was asked for while the statements before it ran.
    cancelled: bool,
}

impl SqlPlusStop {
    /// How many statements are left unsent from the command on, while that
    /// is still to be said.
    pub(super) fn statements_from_here(&self) -> usize {
        if self.reached.is_none() { 1 + self.rest.len() } else { 0 }
    }
}

/// What is said of `statement`, which begins with `command`: the title, then
/// what helps.
fn words(command: &str, statement: &str) -> (String, String) {
    let title = format!("{command} is a SQL*Plus command, not SQL, so it wasn’t sent.");
    let code: Vec<&str> = statement
        .lines()
        .map(str::trim)
        .filter(|l| !(l.is_empty() || l.starts_with("--") || l.starts_with("/*") || l.starts_with('*') || *l == "/"))
        .collect();
    let mut help = Vec::new();
    match command {
        "SET" if code.first().is_some_and(|l| l.to_ascii_uppercase().contains("SERVEROUT")) => {
            help.push("A query tab already shows DBMS_OUTPUT.");
        }
        "EXECUTE" => help.push("To run it here, write the call between BEGIN and END;."),
        // A terminal tab refuses these too.
        "HOST" | "CONNECT" => {}
        _ => help.push("A terminal tab takes SQL*Plus commands."),
    }
    if code.len() > 1 {
        help.push("The lines under it are part of the same statement, as no ; ends it, so they weren’t sent either.");
    }
    (title, help.join(" "))
}

impl QueryTab {
    /// The SQL*Plus command the current (or last) run stopped at, once the
    /// run has got that far.
    pub fn sqlplus_stop(&self) -> Option<&SqlPlusStop> {
        self.sqlplus_stop.as_ref().filter(|s| s.reached == Some(true))
    }

    /// Looks for a command in what a run of `kind` would send. True when
    /// that settles the run: it came first and nothing is sent, or the
    /// statements before it were started on their own.
    pub(super) fn stop_at_sqlplus(&mut self, kind: RunKind, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.sqlplus_stop.is_some() || self.engine(cx) != Some(Engine::Oracle) {
            return false;
        }
        let file = |first: usize, last: usize, cx: &App| (first, self.statement_texts(first, last, cx), true);
        let (base, texts, numbered) = match kind {
            RunKind::Script => file(0, self.statements.len().saturating_sub(1), cx),
            RunKind::Range(first, last) => file(first, last, cx),
            RunKind::Numbered(ix) => file(ix, ix, cx),
            RunKind::Statement => {
                let editor = self.editor.read(cx);
                let (text, selection, cursor) = (editor.value().to_string(), editor.selected_range(), editor.cursor());
                let at_cursor = selection.is_empty();
                let (_, script) = run_text(kind, &text, selection, cursor, Engine::Oracle, |_| None);
                let number = self.cursor_statement.filter(|_| at_cursor);
                (number.unwrap_or(0), split_statements(&script, Engine::Oracle), number.is_some())
            }
            RunKind::Table => return false,
        };
        let Some((k, command)) = texts.iter().enumerate().find_map(|(k, s)| Some((k, sqlplus_command(s)?))) else { return false };
        let (title, help) = words(command, &texts[k]);
        self.sqlplus_stop = Some(SqlPlusStop {
            statement: numbered.then_some(base + k),
            sql: texts[k].trim().to_string(),
            title,
            help,
            first: k == 0,
            number: base + k,
            rest: (base + k + 1..).zip(texts[k + 1..].iter().cloned()).collect(),
            reached: None,
            cancelled: false,
        });
        if k == 0 {
            self.next_run_reason = None;
            self.ran_range.clear(cx);
            self.messages.clear();
            self.clear_not_sent();
            self.end_sqlplus(None, cx);
            cx.emit(QueryTabEvent::RunningChanged);
            cx.notify();
            return true;
        }
        if kind == RunKind::Statement {
            // The selection is cut where it is sent ([`Self::before_sqlplus`]).
            return false;
        }
        let last = base + k - 1;
        let before = if last == base { RunKind::Numbered(base) } else { RunKind::Range(base, last) };
        self.start_checked(before, window, cx);
        true
    }

    /// A selection's `script` without the command it stops at and what
    /// follows.
    pub(super) fn before_sqlplus(&self, kind: RunKind, mut script: String) -> String {
        if kind != RunKind::Statement || self.sqlplus_stop.is_none() {
            return script;
        }
        let command = split_with_ranges(&script, Engine::Oracle).into_iter().find(|r| script.get(r.clone()).is_some_and(|s| sqlplus_command(s).is_some()));
        if let Some(command) = command {
            script.truncate(command.start);
        }
        script
    }

    /// Stop was asked for: the command is not what ended the run.
    pub(super) fn cancel_sqlplus(&mut self) {
        if let Some(stop) = &mut self.sqlplus_stop {
            stop.cancelled = true;
        }
    }

    /// Says (once) what became of the command and what follows it: the run
    /// got as far as it (`before` is `None`), or ended earlier for `before`.
    pub(super) fn end_sqlplus(&mut self, before: Option<Unsent>, cx: &mut Context<Self>) {
        let Some(stop) = self.sqlplus_stop.as_mut().filter(|s| s.reached.is_none()) else { return };
        let before = if stop.cancelled { Some(Unsent::Stopped) } else { before };
        stop.reached = Some(before.is_none());
        let stop = stop.clone();
        match before {
            None => {
                self.push_not_sent(super::not_sent::sqlplus(&stop.title, &stop.help, &stop.sql), cx);
                let help = (!stop.help.is_empty()).then_some(stop.help);
                self.messages.push(Message::new(Tone::Error, stop.title, help).with_problem(messages::Problem::Failed));
                self.push_not_run(stop.rest, Unsent::Failed, cx);
            }
            Some(why) => {
                let rows = std::iter::once((stop.number, stop.sql)).chain(stop.rest).collect();
                self.push_not_run(rows, why, cx);
            }
        }
    }
}
