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
/// (drawn faint, "added by Jnana").
pub(crate) fn is_savepoint_line(line: &str) -> bool {
    let (open, undo) = savepoint_wrap(Engine::Postgres, DRY_RUN_SAVEPOINT);
    let release = savepoint_release(Engine::Postgres, DRY_RUN_SAVEPOINT).unwrap_or_default();
    [open, undo, release].iter().any(|s| same(line, s))
}

/// Follows a dry run's steps: whether the savepoint was set and whether its
/// undo has been sent, so a stop can still send it.
#[derive(Debug, Clone, Default)]
pub(crate) struct SavepointGuard {
    /// The engine, on a dry run's block; `None` on any other.
    engine: Option<Engine>,
    set: bool,
    undone: bool,
}

impl SavepointGuard {
    pub fn new(dry_run: bool, engine: Engine) -> Self {
        Self { engine: dry_run.then_some(engine), ..Self::default() }
    }

    /// Step `sql` ran (`ok`: without an error or a refusal).
    pub fn ran(&mut self, sql: &str, ok: bool) {
        let Some(engine) = self.engine else { return };
        let (open, undo) = savepoint_wrap(engine, DRY_RUN_SAVEPOINT);
        if same(sql, &open) {
            self.set = ok;
            self.undone = false;
        } else if same(sql, &undo) {
            // Sent: whatever it answered, sending it again won't help.
            self.undone = true;
        }
    }

    /// Whether `sql` is the undo or the release this guard sends itself
    /// after a stop (so the "not run" count leaves them out).
    pub fn is_undo(&self, sql: &str) -> bool {
        self.engine.is_some_and(|engine| self.undo_statements(engine).iter().any(|s| same(sql, s)))
    }

    fn undo_statements(&self, engine: Engine) -> Vec<String> {
        let (_, undo) = savepoint_wrap(engine, DRY_RUN_SAVEPOINT);
        std::iter::once(undo).chain(savepoint_release(engine, DRY_RUN_SAVEPOINT)).map(|s| format!("{s};")).collect()
    }

    /// What still has to be sent after the input stopped: the undo and the
    /// release, when the savepoint was set and not undone yet.
    pub fn pending_undo(&self) -> Vec<String> {
        match self.engine {
            Some(engine) if self.set && !self.undone => self.undo_statements(engine),
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failing_statement_inside_the_savepoint_still_gets_its_undo() {
        // SAVEPOINT ran, the agent's UPDATE failed and the input stopped
        // (ON_ERROR_STOP): ROLLBACK TO SAVEPOINT and RELEASE still go.
        let mut g = SavepointGuard::new(true, Engine::Postgres);
        g.ran("SAVEPOINT jnana_dry;", true);
        g.ran("UPDATE orders SET status = 'x' WHERE id = 1;", false);
        assert_eq!(g.pending_undo(), ["ROLLBACK TO SAVEPOINT jnana_dry;", "RELEASE SAVEPOINT jnana_dry;"]);
        // Oracle has no RELEASE.
        let mut o = SavepointGuard::new(true, Engine::Oracle);
        o.ran("savepoint jnana_dry", true);
        o.ran("UPDATE orders SET status = 'x'", false);
        assert_eq!(o.pending_undo(), ["ROLLBACK TO SAVEPOINT jnana_dry;"]);
        // MySQL has it.
        let mut m = SavepointGuard::new(true, Engine::MySql);
        m.ran("SAVEPOINT jnana_dry;", true);
        assert_eq!(m.pending_undo().len(), 2);
    }

    #[test]
    fn nothing_more_is_sent_when_it_isnt_needed() {
        // The undo already ran (the input went on to the end).
        let mut g = SavepointGuard::new(true, Engine::Postgres);
        g.ran("SAVEPOINT jnana_dry;", true);
        g.ran("UPDATE t SET a = 1;", true);
        g.ran("ROLLBACK TO SAVEPOINT jnana_dry;", true);
        assert!(g.pending_undo().is_empty());
        // The savepoint itself failed: there is nothing to go back to.
        let mut f = SavepointGuard::new(true, Engine::Postgres);
        f.ran("SAVEPOINT jnana_dry;", false);
        assert!(f.pending_undo().is_empty());
        // Stopped before the savepoint was set.
        assert!(SavepointGuard::new(true, Engine::Postgres).pending_undo().is_empty());
        // Not a dry run: the user's own SAVEPOINT jnana_dry is theirs.
        let mut u = SavepointGuard::new(false, Engine::Postgres);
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
        let g = SavepointGuard::new(true, Engine::Postgres);
        assert!(g.is_undo("ROLLBACK TO SAVEPOINT jnana_dry;") && g.is_undo("RELEASE SAVEPOINT jnana_dry;"));
        assert!(!g.is_undo("SAVEPOINT jnana_dry;"));
    }
}
