//! How result and message lines are drawn (canvas 6.14, variant D): result
//! lines keep what the console says each part is; the rule under psql's
//! headings becomes a hairline, other rule rows go to half height; errors
//! show the statement and a caret (MariaDB's from its "near '…'"); notices
//! and warnings get a label in their tone; DBMS_OUTPUT a faint bar. The
//! lines' text never changes, so Copy and files get the client's output.

use jnana_db::Engine;
use jnana_db::ValueKind;
use jnana_db::console::{CellKind, FormattedLine, LineRole};

use crate::block::{LabelTone, Line, LineKind, Look, Span, SpanKind};

/// A formatted result line as a block line: footers muted, the rule under
/// psql's headings a hairline (`prev`: the line before it), rule rows at
/// half height, labelled messages in their tone.
pub fn result_line(l: FormattedLine, failed: bool, prev: Option<LineRole>) -> Line {
    let kind = match l.role {
        _ if failed => LineKind::Error,
        LineRole::Footer => LineKind::Muted,
        _ => LineKind::Out,
    };
    let look = match l.role {
        LineRole::HeaderRule if prev == Some(LineRole::Header) => Look::HeaderRule,
        LineRole::Border => Look::Border,
        LineRole::Other if !failed => label(&l.text).map_or(Look::Plain, |(len, tone)| Look::Label { len, tone }),
        _ => Look::Plain,
    };
    let spans = l.spans.into_iter().map(|s| Span { range: s.range, kind: span_kind(s.kind) }).collect();
    Line { look, spans, row: l.row, ..Line::new(kind, l.text) }
}

fn span_kind(k: CellKind) -> SpanKind {
    match k {
        CellKind::Header => SpanKind::Header,
        CellKind::Rule => SpanKind::Rule,
        CellKind::Null => SpanKind::Null,
        CellKind::Value(v) => match v {
            ValueKind::Text => SpanKind::Text,
            ValueKind::Number => SpanKind::Number,
            ValueKind::Bool => SpanKind::Bool,
            ValueKind::Temporal => SpanKind::Temporal,
            ValueKind::Json => SpanKind::Json,
            ValueKind::Binary => SpanKind::Binary,
            ValueKind::Uuid => SpanKind::Uuid,
            _ => SpanKind::Other,
        },
    }
}

/// A message's label: psql's `NOTICE:  `, `WARNING:  `, `DETAIL:  `, mysql's
/// `Warning (Code 1365): `. Its length in bytes (with the spaces after it)
/// and tone.
pub fn label(text: &str) -> Option<(usize, LabelTone)> {
    const PSQL: &[(&str, LabelTone)] = &[
        ("NOTICE", LabelTone::Notice),
        ("INFO", LabelTone::Notice),
        ("LOG", LabelTone::Notice),
        ("DEBUG", LabelTone::Notice),
        ("WARNING", LabelTone::Warning),
        ("ERROR", LabelTone::Error),
        ("DETAIL", LabelTone::Detail),
        ("HINT", LabelTone::Detail),
        ("CONTEXT", LabelTone::Detail),
    ];
    let with_spaces = |end: usize| end + text[end..].len() - text[end..].trim_start_matches(' ').len();
    for (word, tone) in PSQL {
        if text.strip_prefix(word).is_some_and(|r| r.starts_with(':')) {
            return Some((with_spaces(word.len() + 1), *tone));
        }
    }
    for (word, tone) in [("Warning", LabelTone::Warning), ("Note", LabelTone::Notice), ("Error", LabelTone::Error)] {
        let Some(rest) = text.strip_prefix(word).and_then(|r| r.strip_prefix(" (Code ")) else { continue };
        let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        if digits > 0 && rest[digits..].starts_with("):") {
            return Some((with_spaces(text.len() - rest.len() + digits + 2), tone));
        }
    }
    None
}

/// A line the server printed after a statement: DBMS_OUTPUT (Oracle) with
/// its bar, else a notice (PostgreSQL) with its label.
pub fn server_line(engine: Engine, text: &str) -> Line {
    let line = Line::out(text);
    if engine == Engine::Oracle {
        return line.with_look(Look::ServerOutput);
    }
    match label(text) {
        Some((len, tone)) => line.with_look(Look::Label { len, tone }),
        None => line,
    }
}

/// A note after a result ("Warning (Code 1365): …"), with its label.
pub fn note_line(text: &str) -> Line {
    let line = Line::new(LineKind::Note, text);
    match label(text) {
        Some((len, tone)) => line.with_look(Look::Label { len, tone }),
        None => line,
    }
}

/// psql's `LINE 1: …` excerpt in an error: the prefix's length.
fn excerpt_prefix(text: &str) -> Option<usize> {
    let rest = text.strip_prefix("LINE ")?;
    let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    (digits > 0 && rest[digits..].starts_with(": ")).then_some(5 + digits + 2)
}

/// A caret line: spaces, then `^` (psql) or `*` (SQL*Plus).
fn is_caret(text: &str) -> bool {
    matches!(text.trim(), "^" | "*")
}

/// Marks an error's statement excerpt and caret: psql's `LINE n: …` and the
/// `^` under it, a statement line right above a `*`.
pub fn mark_error(lines: &mut [Line]) {
    for i in 0..lines.len() {
        if lines[i].kind != LineKind::Error || !lines[i].look.is_plain() {
            continue;
        }
        if let Some(prefix) = excerpt_prefix(&lines[i].text) {
            lines[i].look = Look::ErrorStatement { prefix };
        } else if is_caret(&lines[i].text) {
            lines[i].look = Look::Caret;
            if i > 0 && lines[i - 1].kind == LineKind::Error && lines[i - 1].look.is_plain() {
                lines[i - 1].look = Look::ErrorStatement { prefix: 0 };
            }
        }
    }
}

/// MariaDB / MySQL: "… near 'orders limit 1' at line 1". The statement's
/// line holding that text and the caret's column (chars), when the text
/// occurs exactly once in `sql`.
pub fn near_caret(message: &str, sql: &str) -> Option<(String, usize)> {
    let start = message.find(" near '")? + " near '".len();
    let rest = &message[start..];
    let near = &rest[..rest.rfind("' at line ")?];
    if near.trim().is_empty() || sql.matches(near).count() != 1 {
        return None;
    }
    let at = sql.find(near)?;
    let line_start = sql[..at].rfind('\n').map_or(0, |i| i + 1);
    let line_end = sql[at..].find('\n').map_or(sql.len(), |i| at + i);
    Some((sql[line_start..line_end].to_string(), sql[line_start..at].chars().count()))
}

/// The statement line and caret MariaDB's error doesn't print: shown only,
/// never written to files or copied.
pub fn near_lines(message: &str, sql: &str) -> Vec<Line> {
    let Some((line, col)) = near_caret(message, sql) else { return Vec::new() };
    let mk = |text: String, look: Look| Line { look, shown_only: true, ..Line::new(LineKind::Error, text) };
    vec![mk(line, Look::ErrorStatement { prefix: 0 }), mk(format!("{}^", " ".repeat(col)), Look::Caret)]
}

/// The line of `input` (from 0) that the error of statement `sql` names;
/// `earlier`: the statements sent before it from the same input. PostgreSQL
/// (and a MariaDB syntax error found by its "near '…'") says a position in
/// the statement; MySQL otherwise "at line N", Oracle only in "ORA-06550:
/// line N" of a PL/SQL block. `None` where the server names no line.
pub fn failed_line(input: &str, earlier: &[String], sql: &str, error: &jnana_db::DbError, engine: Engine) -> Option<usize> {
    let mut from = 0;
    for done in earlier {
        if let Some(at) = input[from..].find(done.trim()) {
            from += at + done.trim().len();
        }
    }
    let whole = sql.trim();
    let first = whole.lines().next().filter(|line| !line.is_empty())?;
    let start = from + input[from..].find(whole).or_else(|| input[from..].find(first))?;
    let number = |after: &str| -> Option<usize> {
        let text = [Some(&error.message), error.detail.as_ref()].into_iter().flatten().find_map(|t| Some(&t[t.find(after)? + after.len()..]))?;
        let digits: String = text.chars().take_while(char::is_ascii_digit).collect();
        digits.parse::<usize>().ok()?.checked_sub(1)
    };
    let within = match (error.position, engine) {
        (Some(position), _) => {
            let leading = sql[..sql.len() - sql.trim_start().len()].matches('\n').count();
            sql.chars().take(position).filter(|c| *c == '\n').count().saturating_sub(leading)
        }
        (None, Engine::MySql) => number(" at line ")?,
        // Its code is taken off the message: "line 3, column 5:".
        (None, Engine::Oracle) if error.code.as_deref() == Some("ORA-06550") => number("line ")?,
        (None, Engine::Oracle | Engine::Postgres) => return None,
    };
    Some(input[..start].matches('\n').count() + within)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_of_psql_and_mysql_messages() {
        assert_eq!(label("NOTICE:  refund queue: 40000 rows"), Some((9, LabelTone::Notice)));
        assert_eq!(label("WARNING:  there is no transaction in progress"), Some((10, LabelTone::Warning)));
        assert_eq!(label("HINT:  No function matches"), Some((7, LabelTone::Detail)));
        assert_eq!(label("Warning (Code 1365): Division by 0"), Some(("Warning (Code 1365): ".len(), LabelTone::Warning)));
        assert_eq!(label("Note (Code 1051): Unknown table"), Some(("Note (Code 1051): ".len(), LabelTone::Notice)));
        assert_eq!(label("NOTICES are fine"), None);
        assert_eq!(label("Warning: Procedure created with compilation errors."), None);
    }

    #[test]
    fn psql_excerpt_and_caret_are_marked() {
        let mut lines = vec![
            Line::new(LineKind::Error, "ERROR:  relation \"nfs.disputes\" does not exist"),
            Line::new(LineKind::Error, "LINE 1: SELECT * FROM nfs.disputes;"),
            Line::new(LineKind::Error, "                      ^"),
        ];
        mark_error(&mut lines);
        assert_eq!(lines[0].look, Look::Plain);
        assert_eq!(lines[1].look, Look::ErrorStatement { prefix: 8 });
        assert_eq!(lines[2].look, Look::Caret);
        let mut ora = vec![Line::new(LineKind::Error, "select balnce from t"), Line::new(LineKind::Error, "       *"), Line::new(LineKind::Error, "ERROR at line 1:")];
        mark_error(&mut ora);
        assert_eq!(ora[0].look, Look::ErrorStatement { prefix: 0 });
        assert_eq!(ora[1].look, Look::Caret);
    }

    #[test]
    fn mariadb_near_gets_a_caret_only_when_unambiguous() {
        let msg = "ERROR 1064 (42000): You have an error in your SQL syntax; check the manual that corresponds to your MariaDB server version for the right syntax to use near 'orders limit 1' at line 1";
        assert_eq!(near_caret(msg, "select id, total form orders limit 1"), Some(("select id, total form orders limit 1".into(), 22)));
        assert_eq!(near_caret(msg, "select 'orders limit 1' form orders limit 1"), None, "twice");
        let multi = "select id\nfrom x\nwhere a = form orders limit 1";
        assert_eq!(near_caret(msg, multi), Some(("where a = form orders limit 1".into(), 15)));
        assert_eq!(near_caret("ERROR 1064 (42000): … near '' at line 1", "select"), None);
        let lines = near_lines(msg, "select id, total form orders limit 1");
        assert!(lines.iter().all(|l| l.shown_only));
        assert_eq!(lines[1].text, format!("{}^", " ".repeat(22)));
    }

    #[test]
    fn server_lines_are_dbms_output_or_notices() {
        assert_eq!(server_line(Engine::Oracle, "Balance after fee: 709.18").look, Look::ServerOutput);
        assert_eq!(server_line(Engine::Postgres, "NOTICE:  hi").look, Look::Label { len: 9, tone: LabelTone::Notice });
        assert_eq!(server_line(Engine::Postgres, "plain").look, Look::Plain);
    }
}
