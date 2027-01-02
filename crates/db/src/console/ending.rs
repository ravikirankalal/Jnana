//! What an input still lacks to be whole: only its last statement's terminator, or something left open.
//!
//! Not here: reading the input into statements (`pg`, `my`, `ora`), and what to do with an unfinished one (the terminal, the agents' tools).

use super::scan::{Open, Scan, Unit};
use super::{Completeness, Console, my, ora, pg};
use crate::Engine;
use crate::sql::TokenKind;

impl Console {
    /// What `input` is still inside at its end, in words; `None`: nothing is
    /// left open (a terminator may still be missing).
    pub fn open_at_end(&self, input: &str) -> Option<&'static str> {
        let scanned = self.scanned(input);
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

    /// Why `input`'s last statement, which only lacks its terminator, is not
    /// given one: a text cut off there can read as whole (`drop table orders`
    /// of `orders_old`, a DELETE before its WHERE), and what it would do is
    /// too much to guess at.
    pub fn risky_to_end(&self, input: &str) -> Option<&'static str> {
        if self.completeness(input) == Completeness::Complete || self.open_at_end(input).is_some() {
            return None;
        }
        let rest = self.scanned(input).rest;
        let rest = rest.trim();
        if crate::irreversible(rest, self.engine).is_some() {
            return Some("it can't be undone");
        }
        crate::gate::unbounded_write_on(rest, self.engine).map(|(verb, _)| if verb == "TRUNCATE" { "it empties the whole table" } else { "it has no WHERE" })
    }

    /// Whether all that follows `input`'s last terminated statement is
    /// comment: nothing is left to end or to send. (MySQL's `/*!…*/` is code.)
    pub fn only_comment_left(&self, input: &str) -> bool {
        let scanned = self.scanned(input);
        scanned.open == Open::None
            && scanned.units.iter().any(|u| matches!(u, Unit::Sql { .. }))
            && !scanned.rest.trim().is_empty()
            && !scanned.rest.contains("/*!")
            && !scanned.rest.contains("/*M!")
            && crate::sql::tokenize(&scanned.rest, self.engine).iter().all(|t| matches!(t.kind, TokenKind::Comment | TokenKind::Whitespace))
    }

    fn scanned(&self, input: &str) -> Scan {
        match self.engine {
            Engine::Postgres => pg::scan(input, &self.vars),
            Engine::MySql => my::scan(input, &self.delimiter),
            Engine::Oracle => ora::scan(input),
        }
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
        // A terminator after only a comment would send an empty statement.
        if self.only_comment_left(input) || self.risky_to_end(input).is_some() {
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
    fn what_a_cut_off_text_could_do_too_much_by_is_left_to_the_agent_to_end() {
        let why = |engine, input| {
            assert_eq!(whole(engine, input), None, "{engine:?}: {input}");
            Console::new(engine).risky_to_end(input)
        };
        for engine in [Engine::Postgres, Engine::MySql, Engine::Oracle] {
            for input in ["delete from orders", "update orders set status = 'x'", "select 1;\ndelete from orders"] {
                assert_eq!(why(engine, input), Some("it has no WHERE"), "{engine:?}: {input}");
            }
        }
        for engine in [Engine::MySql, Engine::Oracle] {
            for input in ["drop table orders", "truncate table orders", "create table t (id int)", "alter table orders add note int"] {
                assert_eq!(why(engine, input), Some("it can't be undone"), "{engine:?}: {input}");
            }
        }
        // PostgreSQL's DDL is transactional; what commits by itself is not.
        assert_eq!(whole(Engine::Postgres, "drop table orders").as_deref(), Some("drop table orders;"));
        assert_eq!(why(Engine::Postgres, "truncate orders"), Some("it empties the whole table"));
        assert_eq!(why(Engine::Postgres, "vacuum orders"), Some("it can't be undone"));
    }

    #[test]
    fn nothing_is_added_where_only_a_comment_is_left() {
        for engine in [Engine::Postgres, Engine::MySql, Engine::Oracle] {
            let input = "insert into t values (1);\n/* done */";
            let console = Console::new(engine);
            assert_eq!(console.terminated(input), None, "{engine:?}");
            assert!(console.completeness(input) == Completeness::Complete || console.only_comment_left(input), "{engine:?}: nothing to end");
            assert!(!console.only_comment_left("/* a note */"), "{engine:?}: with no statement, nothing ran: still said");
            assert!(!console.only_comment_left("insert into t values (1);\nselect 2"), "{engine:?}");
        }
        assert!(!Console::new(Engine::MySql).only_comment_left("select 1;\n/*!50000 drop table t */"), "code, not a comment");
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
