//! Query names in the editor (phase 12, boards Main, EditedRerun,
//! FileScript, Rules): which statements a run (or "Name queries in this
//! file") names, the text edits that write the `-- jnana:` lines, and the
//! note shown after a run. Pure: the tab applies the edits as one undo
//! step and records the names in History.
//!
//! The rules themselves are `jnana_db::names`. This module asks History who
//! last wrote a name: a name Jnana wrote follows the query when it changes;
//! any other name is the user's and is kept.

use std::ops::Range;

use jnana_db::Engine;
use jnana_db::history::{NameRecord, NamedBy};
use jnana_db::names::{self, Above, Decision};

/// What naming may do, from Preferences › Editor › Query names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    /// Add a name to a statement without one.
    pub add: bool,
    /// Write a new name when a Jnana name's query changed.
    pub rename: bool,
}

/// One statement's name after naming.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    /// 0-based, among the statements planned (in text order).
    pub statement: usize,
    pub name: String,
    pub by: NamedBy,
    /// The name it had before, when this naming rewrote it.
    pub was: Option<String>,
    /// Written now (added or rewritten), not already there.
    pub written: bool,
}

/// What naming does to a text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    /// Edits on the original text, in text order, none overlapping.
    pub edits: Vec<(Range<usize>, String)>,
    /// Every planned statement that has a name after naming.
    pub names: Vec<Named>,
}

impl Plan {
    /// Names written now (added or rewritten).
    pub fn written(&self) -> impl Iterator<Item = &Named> {
        self.names.iter().filter(|n| n.written)
    }
}

/// Who wrote the `-- jnana: X` above a statement, as `decide` takes it:
/// the last name Jnana wrote and the SQL it named, when the record says
/// Jnana wrote `X`; else nothing (the name is the user's).
fn last_written<'a>(above: &'a Above, record: Option<&'a NameRecord>) -> (Option<&'a str>, Option<&'a str>) {
    match (above, record) {
        (Above::Jnana(name), Some(rec)) if rec.by == NamedBy::Jnana => (Some(name.as_str()), Some(rec.sql.as_str())),
        _ => (None, None),
    }
}

/// Plans names for `which` (indexes into `ranges`, the statements of
/// `text`). `lookup` answers History's `name_record` for a name.
pub fn plan(
    text: &str,
    ranges: &[Range<usize>],
    which: &[usize],
    engine: Engine,
    options: Options,
    lookup: &dyn Fn(&str) -> Option<NameRecord>,
) -> Plan {
    let mut plan = Plan::default();
    for &ix in which {
        let Some(range) = ranges.get(ix) else { continue };
        let sql = text.get(range.clone()).unwrap_or_default();
        let (above, _) = names::above(text, range.start, engine);
        let record = match &above {
            Above::Jnana(name) => lookup(name),
            _ => None,
        };
        let (last, named_sql) = last_written(&above, record.as_ref());
        let decision = names::decide(&above, sql, last, named_sql, engine);
        let decision = match decision {
            Decision::Add(_) if !options.add => continue,
            Decision::Update { .. } if !options.rename => Decision::Keep,
            d => d,
        };
        match &decision {
            Decision::Add(name) | Decision::Update { new: name, .. } => {
                let Some(edit) = names::edit(text, range.start, &decision, engine) else { continue };
                let was = match &decision {
                    Decision::Update { old, .. } => Some(old.clone()),
                    _ => None,
                };
                plan.edits.push(edit);
                plan.names.push(Named { statement: ix, name: name.clone(), by: NamedBy::Jnana, was, written: true });
            }
            Decision::Keep => {
                if let Above::Jnana(name) = above {
                    let by = record.map(|r| r.by).unwrap_or(NamedBy::User);
                    plan.names.push(Named { statement: ix, name, by, was: None, written: false });
                }
            }
        }
    }
    plan.edits.sort_by_key(|(r, _)| r.start);
    plan
}

/// `text` with `edits` (on the original text, none overlapping) applied.
pub fn apply(text: &str, edits: &[(Range<usize>, String)]) -> String {
    let mut out = text.to_string();
    let mut sorted: Vec<_> = edits.iter().collect();
    sorted.sort_by_key(|(r, _)| std::cmp::Reverse(r.start));
    for (range, new) in sorted {
        out.replace_range(range.clone(), new);
    }
    out
}

/// Where byte `offset` of the original text is after `edits`: shifted by
/// every edit that ends at or before it.
pub fn shift(offset: usize, edits: &[(Range<usize>, String)]) -> usize {
    let mut delta: isize = 0;
    for (range, new) in edits {
        if range.end <= offset {
            delta += new.len() as isize - range.len() as isize;
        } else if range.start < offset {
            // Inside a rewritten line: to the end of the new text.
            return (range.start as isize + delta) as usize + new.len();
        }
    }
    (offset as isize + delta).max(0) as usize
}

/// The smallest stretch of the original text covering every edit, and what
/// it becomes: one replacement, so the edits are one undo step.
pub fn span(text: &str, edits: &[(Range<usize>, String)]) -> Option<(Range<usize>, String)> {
    let start = edits.iter().map(|(r, _)| r.start).min()?;
    let end = edits.iter().map(|(r, _)| r.end).max()?;
    let local: Vec<_> = edits.iter().map(|(r, s)| (r.start - start..r.end - start, s.clone())).collect();
    Some((start..end, apply(&text[start..end], &local)))
}

/// The note shown after a run that named (board Main, EditedRerun).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Note {
    /// One statement got its first name: "Named when you ran it".
    Named { statement_start: usize, name: String },
    /// One statement's Jnana name followed its changed query: "Renamed: the
    /// query changed", "Was: …".
    Renamed { statement_start: usize, name: String, was: String },
    /// A script named several: "Ran 5 statements · 2 named · ⌘Z takes both
    /// names out" (board FileScript).
    Script { ran: usize, named: usize },
}

impl Note {
    /// The note for a run of `ran` statements and its plan; `None` when
    /// nothing was written. `starts`: each planned statement's start in the
    /// text after naming.
    pub fn of(plan: &Plan, ran: usize, starts: &dyn Fn(usize) -> usize) -> Option<Note> {
        let written: Vec<_> = plan.written().collect();
        match written.as_slice() {
            [] => None,
            [one] if ran <= 1 => Some(match &one.was {
                Some(was) => Note::Renamed { statement_start: starts(one.statement), name: one.name.clone(), was: was.clone() },
                None => Note::Named { statement_start: starts(one.statement), name: one.name.clone() },
            }),
            many => Some(Note::Script { ran, named: many.len() }),
        }
    }

    pub fn headline(&self) -> String {
        match self {
            Note::Named { .. } => "Named when you ran it".into(),
            Note::Renamed { .. } => "Renamed: the query changed".into(),
            Note::Script { ran, named } => {
                let statements = if *ran == 1 { "1 statement".to_string() } else { format!("{ran} statements") };
                let takes = match named {
                    1 => "takes the name out",
                    2 => "takes both names out",
                    _ => "takes the names out",
                };
                let takes = format!("{} {takes}", jnana_ui::system_keys("⌘Z", "Ctrl+Z"));
                if *ran == 0 {
                    // Name queries in this file: nothing ran.
                    let queries = if *named == 1 { "1 query".to_string() } else { format!("{named} queries") };
                    return format!("Named {queries} · {takes}");
                }
                format!("Ran {statements} · {named} named · {takes}")
            }
        }
    }

    /// "Was: Refunds in the last 7 days" for a rename.
    pub fn was(&self) -> Option<String> {
        match self {
            Note::Renamed { was, .. } => Some(format!("Was: {was}")),
            _ => None,
        }
    }
}

/// Byte ranges of `text`'s statements as a run splits them.
pub fn statement_ranges(text: &str, engine: Engine) -> Vec<Range<usize>> {
    jnana_db::sql::split_with_ranges(text, engine)
}

#[cfg(test)]
mod tests {
    use chrono::Local;

    use super::*;

    const ON: Options = Options { add: true, rename: true };

    fn none(_: &str) -> Option<NameRecord> {
        None
    }

    fn plan_all(text: &str, lookup: &dyn Fn(&str) -> Option<NameRecord>, options: Options) -> (Plan, String) {
        let ranges = statement_ranges(text, Engine::Postgres);
        let which: Vec<usize> = (0..ranges.len()).collect();
        let plan = plan(text, &ranges, &which, Engine::Postgres, options, lookup);
        let out = apply(text, &plan.edits);
        (plan, out)
    }

    #[test]
    fn a_statement_without_a_name_is_named_when_it_runs() {
        let text = "select * from payments where status = 'failed'";
        let (plan, out) = plan_all(text, &none, ON);
        assert!(out.starts_with("-- jnana: "), "{out}");
        assert!(out.ends_with(text));
        assert_eq!(plan.names.len(), 1);
        assert!(plan.names[0].written);
        assert_eq!(plan.names[0].by, NamedBy::Jnana);
        let note = Note::of(&plan, 1, &|_| 0).unwrap();
        assert_eq!(note.headline(), "Named when you ran it");
        // With names on run off, nothing is written.
        let (plan, out) = plan_all(text, &none, Options { add: false, rename: true });
        assert!(plan.edits.is_empty());
        assert_eq!(out, text);
    }

    #[test]
    fn a_jnana_name_follows_its_changed_query_and_a_users_name_stays() {
        let text = "-- jnana: Failed payments\nselect * from payments where status = 'refunded'";
        let jnana = |name: &str| {
            Some(NameRecord { by: NamedBy::Jnana, sql: format!("select * from payments where status = 'failed' -- {name}"), at: Local::now() })
        };
        let (plan, out) = plan_all(text, &jnana, ON);
        assert!(!out.contains("Failed payments"), "{out}");
        let named = &plan.names[0];
        assert_eq!(named.was.as_deref(), Some("Failed payments"));
        let note = Note::of(&plan, 1, &|_| 0).unwrap();
        assert_eq!(note.headline(), "Renamed: the query changed");
        assert_eq!(note.was().as_deref(), Some("Was: Failed payments"));
        // Rename when the query changes off: kept.
        let (plan, out) = plan_all(text, &jnana, Options { add: true, rename: false });
        assert_eq!(out, text);
        assert!(!plan.names[0].written);
        // The user's own name (or one History never saw Jnana write) is kept.
        let user = |_: &str| Some(NameRecord { by: NamedBy::User, sql: String::new(), at: Local::now() });
        for lookup in [&user as &dyn Fn(&str) -> Option<NameRecord>, &none] {
            let (plan, out) = plan_all(text, lookup, ON);
            assert_eq!(out, text);
            assert_eq!(plan.names[0].by, NamedBy::User);
            assert!(Note::of(&plan, 1, &|_| 0).is_none());
        }
    }

    #[test]
    fn other_comments_are_left_alone_and_a_script_is_one_note() {
        let text = "-- a note\nselect 1 from orders;\n\nselect status, count(*) from orders group by status;\n\nupdate orders set closed = true where status = 'paid';\n";
        let (plan, out) = plan_all(text, &none, ON);
        assert!(out.starts_with("-- a note\nselect 1"), "{out}");
        assert_eq!(plan.written().count(), 2, "{out}");
        let undo = jnana_ui::system_keys("⌘Z", "Ctrl+Z");
        assert_eq!(Note::of(&plan, 3, &|_| 0).unwrap().headline(), format!("Ran 3 statements · 2 named · {undo} takes both names out"));
        assert_eq!(Note::Script { ran: 0, named: 3 }.headline(), format!("Named 3 queries · {undo} takes the names out"), "no run: Name queries in this file");
        // One replacement covers both edits: one undo step.
        let (range, new) = span(text, &plan.edits).unwrap();
        let mut once = text.to_string();
        once.replace_range(range, &new);
        assert_eq!(once, out);
    }

    #[test]
    fn offsets_follow_the_inserted_lines() {
        let edits = vec![(0..0, "-- jnana: A\n".to_string()), (10..10, "-- jnana: B\n".to_string())];
        assert_eq!(shift(0, &edits), 12);
        assert_eq!(shift(5, &edits), 17);
        assert_eq!(shift(10, &edits), 34);
        assert_eq!(shift(11, &edits), 35);
    }
}
