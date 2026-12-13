//! A dry run inside the user's open transaction runs under the savepoint
//! `jnana_dry` (phase 14e): SAVEPOINT, the agent's statement, ROLLBACK TO
//! SAVEPOINT, RELEASE SAVEPOINT (not on Oracle). The undo is always sent,
//! also when the statement fails and the input stops there (ON_ERROR_STOP,
//! WHENEVER SQLERROR, a refusal, Esc): the user's transaction never keeps
//! the dry run's effects, and on PostgreSQL never stays aborted by it.

use jnana_db::{DRY_RUN_SAVEPOINT, Engine, savepoint_release, savepoint_wrap};

use crate::tab::sql_key;

fn same(a: &str, b: &str) -> bool {
    sql_key(a).eq_ignore_ascii_case(&sql_key(b))
}

/// Whether `line` is one of the savepoint lines Jnana adds around a dry run
/// (drawn faded, "dry run by Jnana" / "rolled back by Jnana").
pub(crate) fn is_savepoint_line(line: &str) -> bool {
    let (open, undo) = savepoint_wrap(Engine::Postgres, DRY_RUN_SAVEPOINT);
    let release = savepoint_release(Engine::Postgres, DRY_RUN_SAVEPOINT).unwrap_or_default();
    [open, undo, release].iter().any(|s| same(line, s))
}

/// How a dry run is wrapped, read from its first statement.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Form {
    /// No statement has run yet.
    #[default]
    Unknown,
    /// SAVEPOINT jnana_dry … ROLLBACK TO SAVEPOINT (inside the user's
    /// transaction, 14e).
    Savepoint,
    /// BEGIN / START TRANSACTION … ROLLBACK.
    Begin,
    /// Oracle: no BEGIN; the first write opens the transaction, ROLLBACK
    /// ends it.
    Implicit,
}

fn is_begin(sql: &str) -> bool {
    matches!(sql_key(sql).to_ascii_uppercase().as_str(), "BEGIN" | "BEGIN WORK" | "BEGIN TRANSACTION" | "START TRANSACTION")
}

fn is_rollback(sql: &str) -> bool {
    matches!(sql_key(sql).to_ascii_uppercase().as_str(), "ROLLBACK" | "ROLLBACK WORK" | "ROLLBACK TRANSACTION")
}

/// Follows a dry run's steps: whether its transaction or savepoint was
/// opened and whether its undo has been sent, so every stop (an error, a
/// refusal, Esc, a question) still sends it.
#[derive(Debug, Clone, Default)]
pub(crate) struct DryRunGuard {
    /// The engine, on a dry run's block; `None` on any other.
    engine: Option<Engine>,
    form: Form,
    set: bool,
    undone: bool,
}

impl DryRunGuard {
    pub fn new(dry_run: bool, engine: Engine) -> Self {
        Self { engine: dry_run.then_some(engine), ..Self::default() }
    }

    /// A dry run picked up after it stopped (Run anyway on its block), its
    /// form from the lines Jnana added: its transaction or savepoint counts
    /// as open, so a stop sends the undo (only while a transaction is open).
    pub fn resumed(engine: Engine, added: &[String]) -> Self {
        let (open, _) = savepoint_wrap(engine, DRY_RUN_SAVEPOINT);
        let form = if added.iter().any(|a| same(a, &open)) {
            Form::Savepoint
        } else if added.iter().any(|a| is_begin(a)) {
            Form::Begin
        } else {
            Form::Implicit
        };
        Self { engine: Some(engine), form, set: true, undone: false }
    }

    /// Whether this is a dry run's block.
    pub fn active(&self) -> bool {
        self.engine.is_some()
    }

    /// Step `sql` ran (`ok`: without an error or a refusal).
    pub fn ran(&mut self, sql: &str, ok: bool) {
        let Some(engine) = self.engine else { return };
        let (open, undo) = savepoint_wrap(engine, DRY_RUN_SAVEPOINT);
        match self.form {
            Form::Unknown => {
                if same(sql, &open) {
                    self.form = Form::Savepoint;
                    self.set = ok;
                } else if is_begin(sql) {
                    self.form = Form::Begin;
                    self.set = ok;
                } else {
                    // Oracle's form: whatever ran may have opened it; the
                    // undo goes only while a transaction is open.
                    self.form = Form::Implicit;
                    self.set = true;
                }
            }
            Form::Savepoint if same(sql, &open) => {
                self.set = ok;
                self.undone = false;
            }
            // Sent: whatever it answered, sending it again won't help.
            Form::Savepoint if same(sql, &undo) => self.undone = true,
            Form::Begin | Form::Implicit if is_rollback(sql) => self.undone = true,
            _ => {}
        }
    }

    /// Whether `sql` is the undo (or the release) this guard sends itself
    /// after a stop (so the "not run" count leaves them out).
    pub fn is_undo(&self, sql: &str) -> bool {
        self.engine.is_some_and(|engine| self.undo_statements(engine).iter().any(|s| same(sql, s)))
    }

    fn undo_statements(&self, engine: Engine) -> Vec<String> {
        match self.form {
            Form::Unknown => Vec::new(),
            Form::Savepoint => {
                let (_, undo) = savepoint_wrap(engine, DRY_RUN_SAVEPOINT);
                std::iter::once(undo).chain(savepoint_release(engine, DRY_RUN_SAVEPOINT)).map(|s| format!("{s};")).collect()
            }
            Form::Begin | Form::Implicit => vec!["ROLLBACK;".to_string()],
        }
    }

    /// What still has to be sent after the input stopped: the undo (and the
    /// release), when the dry run opened its transaction or savepoint and
    /// hasn't undone it yet. Send it only while a transaction is open.
    pub fn pending_undo(&self) -> Vec<String> {
        match self.engine {
            Some(engine) if self.set && !self.undone => self.undo_statements(engine),
            _ => Vec::new(),
        }
    }

    /// The line above the undo it sends.
    pub fn undo_line(&self) -> &'static str {
        match self.form {
            Form::Savepoint => "Back to the savepoint: the dry run leaves nothing in your transaction.",
            _ => "Rolled back: the dry run changed nothing.",
        }
    }
}

/// What a dry run does when the gate asks first (phase 14 QA): a dry run is
/// rolled back, so it runs past "no WHERE" and EXPLAIN ANALYZE, as the
/// token would; a statement that commits by itself is refused, never run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DryQuestion {
    RunPast,
    Refuse(String),
}

pub(crate) fn dry_run_question(reasons: &[jnana_db::Reason]) -> DryQuestion {
    match reasons.iter().find_map(|r| match r {
        jnana_db::Reason::ImplicitCommit { verb, .. } => Some(verb.clone()),
        _ => None,
    }) {
        Some(verb) => DryQuestion::Refuse(refusal(&verb)),
        None => DryQuestion::RunPast,
    }
}

fn refusal(verb: &str) -> String {
    format!("A dry run doesn't run {verb}: it commits by itself, so it couldn't be rolled back. Nothing was run.")
}

/// A statement of a dry run's block that commits by itself (DDL on MySQL
/// and Oracle, …): refused before it is sent, whatever the gate's
/// preferences. The dry run's own lines (`added`: BEGIN, ROLLBACK, the
/// savepoint's) are Jnana's and run.
pub(crate) fn dry_run_refusal(sql: &str, engine: Engine, added: &[String]) -> Option<String> {
    if added.iter().any(|a| same(a, sql)) || !jnana_db::commits_implicitly(sql, engine) {
        return None;
    }
    let verb = jnana_db::gate::implicit_commit_verb(sql);
    Some(refusal(&verb))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failing_statement_inside_the_savepoint_still_gets_its_undo() {
        // SAVEPOINT ran, the agent's UPDATE failed and the input stopped
        // (ON_ERROR_STOP): ROLLBACK TO SAVEPOINT and RELEASE still go.
        let mut g = DryRunGuard::new(true, Engine::Postgres);
        g.ran("SAVEPOINT jnana_dry;", true);
        g.ran("UPDATE orders SET status = 'x' WHERE id = 1;", false);
        assert_eq!(g.pending_undo(), ["ROLLBACK TO SAVEPOINT jnana_dry;", "RELEASE SAVEPOINT jnana_dry;"]);
        // Oracle has no RELEASE.
        let mut o = DryRunGuard::new(true, Engine::Oracle);
        o.ran("savepoint jnana_dry", true);
        o.ran("UPDATE orders SET status = 'x'", false);
        assert_eq!(o.pending_undo(), ["ROLLBACK TO SAVEPOINT jnana_dry;"]);
        // MySQL has it.
        let mut m = DryRunGuard::new(true, Engine::MySql);
        m.ran("SAVEPOINT jnana_dry;", true);
        assert_eq!(m.pending_undo().len(), 2);
    }

    #[test]
    fn nothing_more_is_sent_when_it_isnt_needed() {
        // The undo already ran (the input went on to the end).
        let mut g = DryRunGuard::new(true, Engine::Postgres);
        g.ran("SAVEPOINT jnana_dry;", true);
        g.ran("UPDATE t SET a = 1;", true);
        g.ran("ROLLBACK TO SAVEPOINT jnana_dry;", true);
        assert!(g.pending_undo().is_empty());
        // The savepoint itself failed: there is nothing to go back to.
        let mut f = DryRunGuard::new(true, Engine::Postgres);
        f.ran("SAVEPOINT jnana_dry;", false);
        assert!(f.pending_undo().is_empty());
        // Stopped before the savepoint was set.
        assert!(DryRunGuard::new(true, Engine::Postgres).pending_undo().is_empty());
        // Not a dry run: the user's own SAVEPOINT jnana_dry is theirs.
        let mut u = DryRunGuard::new(false, Engine::Postgres);
        u.ran("SAVEPOINT jnana_dry;", true);
        assert!(u.pending_undo().is_empty());
        assert!(!u.is_undo("ROLLBACK TO SAVEPOINT jnana_dry;"));
    }

    /// The agent's one-line script inside the savepoint wrap runs as one
    /// statement each on Oracle (the console's splitter, db-owner).
    #[test]
    fn the_savepoint_wrap_around_a_one_line_script_splits_on_oracle() {
        use jnana_db::console::{Console, Step};
        let wrapped = "SAVEPOINT jnana_dry;\nUPDATE t SET a = 1 WHERE id = 1; UPDATE t SET a = 2 WHERE id = 2;\nROLLBACK TO SAVEPOINT jnana_dry;";
        let sql: Vec<String> = Console::new(Engine::Oracle)
            .parse(wrapped)
            .into_iter()
            .filter_map(|s| match s {
                Step::Sql { text, .. } => Some(text),
                _ => None,
            })
            .collect();
        assert_eq!(sql, ["SAVEPOINT jnana_dry", "UPDATE t SET a = 1 WHERE id = 1", "UPDATE t SET a = 2 WHERE id = 2", "ROLLBACK TO SAVEPOINT jnana_dry"]);
    }

    #[test]
    fn the_savepoint_lines_are_jnanas() {
        for line in ["SAVEPOINT jnana_dry;", "ROLLBACK TO SAVEPOINT jnana_dry;", "release savepoint jnana_dry", "  RELEASE SAVEPOINT jnana_dry ;"] {
            assert!(is_savepoint_line(line), "{line}");
        }
        assert!(!is_savepoint_line("SAVEPOINT mine;"));
        assert!(!is_savepoint_line("UPDATE t SET a = 1;"));
        let mut g = DryRunGuard::new(true, Engine::Postgres);
        g.ran("SAVEPOINT jnana_dry;", true);
        assert!(g.is_undo("ROLLBACK TO SAVEPOINT jnana_dry;") && g.is_undo("RELEASE SAVEPOINT jnana_dry;"));
        assert!(!g.is_undo("SAVEPOINT jnana_dry;"));
    }

    /// Each form of dry run (BEGIN, savepoint, Oracle's) stopped at each
    /// place still ends with its undo, so no transaction of its own stays
    /// open and nothing it changed is kept.
    #[test]
    fn every_form_of_dry_run_sends_its_undo_when_it_stops() {
        // PostgreSQL / MySQL outside a transaction: BEGIN … ROLLBACK.
        for (engine, begin) in [(Engine::Postgres, "BEGIN;"), (Engine::MySql, "START TRANSACTION;")] {
            // The write failed (or was refused, or Esc) after BEGIN.
            let mut g = DryRunGuard::new(true, engine);
            g.ran(begin, true);
            g.ran("UPDATE orders SET status = 'x';", false);
            assert_eq!(g.pending_undo(), ["ROLLBACK;"], "{engine:?}");
            assert!(g.is_undo("ROLLBACK;") && !g.is_undo("ROLLBACK TO SAVEPOINT jnana_dry;"));
            assert_eq!(g.undo_line(), "Rolled back: the dry run changed nothing.");
            // Ran to its end: its own ROLLBACK went, nothing more.
            let mut done = DryRunGuard::new(true, engine);
            done.ran(begin, true);
            done.ran("UPDATE orders SET status = 'x' WHERE id = 1;", true);
            done.ran("ROLLBACK;", true);
            assert!(done.pending_undo().is_empty());
            // BEGIN itself failed: nothing of its own is open.
            let mut failed = DryRunGuard::new(true, engine);
            failed.ran(begin, false);
            assert!(failed.pending_undo().is_empty());
        }
        // Inside the user's transaction: the savepoint.
        let mut s = DryRunGuard::new(true, Engine::Postgres);
        s.ran("SAVEPOINT jnana_dry;", true);
        s.ran("DELETE FROM orders;", true);
        assert_eq!(s.pending_undo(), ["ROLLBACK TO SAVEPOINT jnana_dry;", "RELEASE SAVEPOINT jnana_dry;"], "stopped before its undo (Esc)");
        assert_eq!(s.undo_line(), "Back to the savepoint: the dry run leaves nothing in your transaction.");
        // Oracle outside a transaction: no BEGIN; the preview or the write
        // opens it, ROLLBACK ends it.
        let mut o = DryRunGuard::new(true, Engine::Oracle);
        o.ran("SELECT * FROM orders WHERE id = 1;", true);
        o.ran("UPDATE orders SET status = 'x' WHERE id = 1;", false);
        assert_eq!(o.pending_undo(), ["ROLLBACK;"]);
        let mut od = DryRunGuard::new(true, Engine::Oracle);
        od.ran("UPDATE orders SET status = 'x' WHERE id = 1;", true);
        od.ran("ROLLBACK;", true);
        assert!(od.pending_undo().is_empty());
        // Not a dry run: the user's BEGIN is theirs.
        let mut user = DryRunGuard::new(false, Engine::Postgres);
        user.ran("BEGIN;", true);
        assert!(user.pending_undo().is_empty() && !user.active());
    }

    #[test]
    fn a_dry_run_runs_past_jnanas_questions_but_never_runs_what_commits_itself() {
        let no_where = jnana_db::Reason::UnboundedWrite { verb: "UPDATE".into(), table: Some("orders".into()) };
        let analyze = jnana_db::Reason::AnalyzeRuns { verb: "UPDATE".into() };
        assert_eq!(dry_run_question(&[no_where.clone()]), DryQuestion::RunPast, "rolled back anyway: no question");
        assert_eq!(dry_run_question(&[analyze]), DryQuestion::RunPast);
        let ddl = jnana_db::Reason::ImplicitCommit { verb: "CREATE TABLE".into(), engine: Engine::Oracle };
        assert!(matches!(dry_run_question(&[no_where, ddl]), DryQuestion::Refuse(m) if m.starts_with("A dry run doesn't run CREATE TABLE")));
        // Refused before it is sent, whatever the preferences.
        assert!(dry_run_refusal("CREATE TABLE t (a int)", Engine::Oracle, &[]).is_some());
        assert!(dry_run_refusal("CREATE TABLE t (a int)", Engine::MySql, &[]).is_some());
        assert!(dry_run_refusal("CREATE TABLE t (a int)", Engine::Postgres, &[]).is_none(), "PostgreSQL's DDL rolls back");
        assert!(dry_run_refusal("UPDATE t SET a = 1", Engine::Oracle, &[]).is_none());
        // The dry run's own START TRANSACTION is Jnana's, not refused.
        let added = vec!["START TRANSACTION;".to_string(), "ROLLBACK;".to_string()];
        assert!(dry_run_refusal("START TRANSACTION", Engine::MySql, &added).is_none());
    }
}
