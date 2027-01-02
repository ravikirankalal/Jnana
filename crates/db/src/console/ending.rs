//! What an input still lacks to be whole: only its last statement's terminator, or something left open.
//!
//! Not here: reading the input into statements (`pg`, `my`, `ora`), and what to do with an unfinished one (the terminal, the agents' tools).

use super::scan::{Open, Unit};
use super::{Completeness, Console, my, ora, pg};
use crate::Engine;
use crate::sql::TokenKind;

impl Console {
    /// What `input` is still inside at its end, in words; `None`: nothing is
    /// left open (a terminator may still be missing).
    pub fn open_at_end(&self, input: &str) -> Option<&'static str> {
        let scanned = match self.engine {
            Engine::Postgres => pg::scan(input, &self.vars),
            Engine::MySql => my::scan(input, &self.delimiter),
            Engine::Oracle => ora::scan(input),
        };
        Some(match scanned.open {
            Open::Single => "a quoted string",
            Open::Double => "a quoted name",
            Open::Backtick => "a backtick-quoted name",
            Open::Comment => "a comment",
            Open::Dollar => "a dollar-quoted body",
            Open::Paren => "a parenthesis",
            Open::Block => "a PL/SQL block with no line holding only / after it",
            // The mysql and SQL*Plus readers don't count parentheses.
            Open::None if open_bracket(&scanned.rest, self.engine) => "a parenthesis",
            Open::None => return None,
        })
    }

    /// `input` with the engine's own terminator added, where that is all its
    /// last statement lacks: for an input that is whole by definition (an
    /// agent's), where a person would go on typing. `None`: it is complete
    /// as it is, or something in it is unfinished.
    pub fn terminated(&self, input: &str) -> Option<String> {
        let input = input.trim_end();
        if self.completeness(input) == Completeness::Complete || self.open_at_end(input).is_some() {
            return None;
        }
        // SQL*Plus: a blank line set a statement aside, unrun: what follows
        // it may be the rest of that one, never sent on its own.
        if self.engine == Engine::Oracle && ora::scan(input).units.iter().any(|u| matches!(u, Unit::Kept(_))) {
            return None;
        }
        let end = if self.engine == Engine::MySql { self.delimiter.as_str() } else { ";" };
        // On a line of its own where the last one ends in a comment.
        [format!("{input}{end}"), format!("{input}\n{end}")].into_iter().find(|whole| self.completeness(whole) == Completeness::Complete)
    }
}

fn open_bracket(sql: &str, engine: Engine) -> bool {
    let mut depth = 0i32;
    for t in crate::sql::tokenize(sql, engine) {
        if t.kind == TokenKind::Punct {
            match sql.get(t.start..t.end) {
                Some("(") => depth += 1,
                Some(")") => depth -= 1,
                _ => {}
            }
        }
    }
    depth > 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn whole(engine: Engine, input: &str) -> Option<String> {
        Console::new(engine).terminated(input)
    }

    #[test]
    fn a_statement_that_only_lacks_its_terminator_gets_the_engine_s() {
        for engine in [Engine::Postgres, Engine::MySql, Engine::Oracle] {
            assert_eq!(whole(engine, "select 1 from t").as_deref(), Some("select 1 from t;"), "{engine:?}");
            assert_eq!(whole(engine, "update t set a = (1 + 2) where id = 1\n").as_deref(), Some("update t set a = (1 + 2) where id = 1;"), "{engine:?}");
            assert_eq!(whole(engine, "insert into t values (1);\ninsert into t values (2)").as_deref(), Some("insert into t values (1);\ninsert into t values (2);"), "{engine:?}");
            assert_eq!(whole(engine, "select ')' from t -- all of it").as_deref(), Some("select ')' from t -- all of it\n;"), "{engine:?}: not inside the comment");
            assert_eq!(whole(engine, "select 1 from t;"), None, "{engine:?}: already whole");
        }
    }

    #[test]
    fn what_is_unfinished_stays_unfinished() {
        for engine in [Engine::Postgres, Engine::MySql, Engine::Oracle] {
            for input in ["select 'abc", "select \"abc from t", "select 1 /* note", "delete from t where id in (1, 2"] {
                assert_eq!(whole(engine, input), None, "{engine:?}: {input}");
                assert!(Console::new(engine).open_at_end(input).is_some(), "{engine:?}: {input}");
            }
        }
        assert_eq!(whole(Engine::Postgres, "do $$ begin null; end"), None);
        assert_eq!(whole(Engine::MySql, "select `a from t"), None);
    }

    #[test]
    fn a_pl_sql_block_waits_for_its_slash_and_client_commands_are_left_alone() {
        assert_eq!(whole(Engine::Oracle, "begin null; end;"), None);
        assert_eq!(Console::new(Engine::Oracle).open_at_end("begin null; end;"), Some("a PL/SQL block with no line holding only / after it"));
        assert_eq!(whole(Engine::Oracle, "begin null; end;\n/"), None);
        assert_eq!(whole(Engine::Oracle, "delete from t\n\nwhere id = 1"), None, "a blank line set the first part aside");
        for (engine, command) in [(Engine::Postgres, "\\d t"), (Engine::MySql, "use shop"), (Engine::Oracle, "describe t")] {
            assert_eq!(whole(engine, command), None, "{engine:?}: {command}");
        }
    }
}
