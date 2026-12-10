//! A block's output as an agent reads it (`run`, `read_terminal`): the
//! terminal's text, kept to a size an agent can use.
//!
//! - **Long values.** A cell wider than [`CELL_CHARS`] is cut there and
//!   marked "…(5000 chars)"; its column's padding and rule shrink to match,
//!   so `SELECT repeat('x', 5000)` is not 15 000 characters of spaces and
//!   dashes. A line outside a table longer than [`LINE_CHARS`] is cut the
//!   same way.
//! - **Many lines.** Past the line limit the result's footer ("(2000
//!   rows)", "2000 rows selected.") is kept after a "…" line, and the note
//!   says how many rows show and how to get the rest.
//!
//! What the user sees in the terminal is unchanged.

use crate::block::Block;

/// A cell's most characters in an agent's answer.
pub const CELL_CHARS: usize = 500;
/// A line's most characters outside a table.
pub const LINE_CHARS: usize = 2000;
/// The note when a cut value has columns after it.
const MISALIGNED_NOTE: &str = "rows with a cut value are not aligned; columns stay separated by |";
/// The same for SQL*Plus, whose columns only spaces separate.
const MISALIGNED_SPACED_NOTE: &str = "rows with a cut value are not aligned; read them by the column order";

/// Whether a table's rule puts `|` (or a box joint) between its columns:
/// psql and mysql do, SQL*Plus doesn't.
fn has_bars(lines: &[String]) -> bool {
    lines.iter().any(|l| is_rule(l) && l.contains(['|', '+', '┼', '╪', '┬', '┴']))
}
/// The note on cut values, with how to read the rest.
const CUT_NOTE: &str = "values longer than 500 characters are cut, marked …(N chars); read the rest in parts with substring(col, from, 500) (Oracle: DBMS_LOB.SUBSTR(col, 500, from))";

/// A block's output for an agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentOutput {
    /// The output, cut as described above.
    pub text: String,
    /// The block's output lines in full (before any cut).
    pub lines: usize,
    /// Lines or values were cut.
    pub truncated: bool,
    /// What was cut and how to get the rest; `None` when nothing was.
    pub note: Option<String>,
    /// The statements db rewrote before sending, with what it sent (Oracle's
    /// LIMIT as FETCH FIRST); empty when it sent them as typed.
    pub ran_as: Vec<crate::block::RanAs>,
}

impl Block {
    /// The block's output as an agent reads it, at most `max_lines` lines
    /// (the footer and a "…" line among them).
    pub fn agent_output(&self, max_lines: usize) -> AgentOutput {
        let lines: Vec<&str> = self.lines.iter().filter(|l| !l.shown_only).map(|l| l.text.as_str()).collect();
        AgentOutput { ran_as: self.ran_as.clone(), ..agent_output(&lines, self.table.as_ref().map(|t| t.rows.len()), max_lines) }
    }
}

/// A rule's dash: ASCII (mysql, SQL*Plus) or the box line Jnana's psql
/// tables use (`──┼──`).
fn is_dash(c: char) -> bool {
    matches!(c, '-' | '─' | '═')
}

/// A rule under a header: dashes, with `+`, `|`, box joints or spaces
/// between columns (psql, mysql, SQL*Plus).
fn is_rule(line: &str) -> bool {
    let t = line.trim_end();
    t.chars().filter(|c| is_dash(*c)).count() >= 3
        && t.chars().all(|c| is_dash(c) || matches!(c, '+' | '|' | ' ' | '┼' | '│' | '╪' | '┬' | '┴' | '├' | '┤' | '┌' | '┐' | '└' | '┘'))
}

/// A character's terminal columns, as the console aligns tables (wide CJK
/// and emoji take two).
fn char_cols(c: char) -> usize {
    let u = c as u32;
    let wide = (0x1100..=0x115F).contains(&u)
        || (0x2E80..=0xA4CF).contains(&u)
        || (0xAC00..=0xD7A3).contains(&u)
        || (0xF900..=0xFAFF).contains(&u)
        || (0xFE30..=0xFE4F).contains(&u)
        || (0xFF00..=0xFF60).contains(&u)
        || (0xFFE0..=0xFFE6).contains(&u)
        || (0x1F300..=0x1F64F).contains(&u)
        || (0x1F900..=0x1F9FF).contains(&u)
        || (0x20000..=0x3FFFD).contains(&u);
    if wide { 2 } else { 1 }
}

fn cols(s: &str) -> usize {
    s.chars().map(char_cols).sum()
}

/// `line` split at display columns `from` and `to`: before, the cell, after.
fn split_cols(line: &str, from: usize, to: usize) -> (String, String, String) {
    let (mut before, mut mid, mut after) = (String::new(), String::new(), String::new());
    let mut at = 0;
    for c in line.chars() {
        if at < from {
            before.push(c);
        } else if at < to {
            mid.push(c);
        } else {
            after.push(c);
        }
        at += char_cols(c);
    }
    (before, mid, after)
}

/// The line that closes a result: "(3 rows)", "3 rows in set (0.00 sec)",
/// "3 rows selected.", "no rows selected", "Empty set".
fn is_footer(line: &str) -> bool {
    let t = line.trim();
    let lower = t.to_ascii_lowercase();
    (t.starts_with('(') && t.ends_with(')') && lower.contains("row"))
        || lower.contains(" rows in set")
        || lower.contains(" row in set")
        || lower.ends_with(" rows selected.")
        || lower.ends_with(" row selected.")
        || lower == "no rows selected"
        || lower.starts_with("empty set")
}

/// One result table among the lines: `start..end`, its rule's columns
/// (char ranges of dashes) and where its rows begin.
struct Section {
    start: usize,
    end: usize,
    rows_from: usize,
    columns: Vec<(usize, usize)>,
}

fn sections(lines: &[&str]) -> Vec<Section> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if !is_rule(lines[i]) {
            i += 1;
            continue;
        }
        let start = if i > 0 && !lines[i - 1].trim().is_empty() && !is_rule(lines[i - 1]) && !is_footer(lines[i - 1]) { i - 1 } else { i };
        // Rows follow the first rule that has a line above it (psql and
        // SQL*Plus: header, rule; mysql: border, header, border).
        let mut rule = i;
        let mut rows_from = None;
        let mut end = i;
        while end < lines.len() && !lines[end].trim().is_empty() && !is_footer(lines[end]) {
            if rows_from.is_none() && is_rule(lines[end]) && end > start && !is_rule(lines[end - 1]) {
                rule = end;
                rows_from = Some(end + 1);
            }
            end += 1;
        }
        let columns = dash_runs(lines[rule]);
        out.push(Section { start, end, rows_from: rows_from.unwrap_or(i + 1), columns });
        i = end.max(i + 1);
    }
    out
}

/// The column ranges of the runs of dashes in a rule (every rule
/// character takes one column).
fn dash_runs(rule: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut from = None;
    for (k, c) in rule.chars().chain(std::iter::once(' ')).enumerate() {
        match (is_dash(c), from) {
            (true, None) => from = Some(k),
            (false, Some(s)) => {
                out.push((s, k));
                from = None;
            }
            _ => {}
        }
    }
    out
}

/// `value` cut to `max` characters with "…(N chars)", or as is.
fn cut(value: &str, max: usize) -> (String, bool) {
    let n = value.chars().count();
    if n <= max {
        return (value.to_string(), false);
    }
    let marked = format!("{}…({n} chars)", value.chars().take(max).collect::<String>());
    // Only when it gets shorter: a value just over the limit stays whole
    // (so a cut column never grows past its old width).
    if marked.chars().count() < n { (marked, true) } else { (value.to_string(), false) }
}

/// Narrows a section's columns wider than [`CELL_CHARS`]: whether a value
/// was cut, and whether a cut value has columns after it (its row is then
/// out of line).
fn narrow(lines: &mut [String], s: &Section) -> (bool, bool) {
    let mut any = false;
    let mut misaligned = false;
    // Right to left, so the columns to the left keep their places.
    for &(from, to) in s.columns.iter().rev().filter(|(a, b)| b - a > CELL_CHARS) {
        // What each line's cell becomes, then the column's new width. The
        // cells are cut at display columns (an emoji takes two), as the
        // console aligned them.
        // (text, the rule's dash, more columns after it, the value was cut)
        let mut cells: Vec<Option<(String, Option<char>, bool, bool)>> = Vec::with_capacity(s.end - s.start);
        for line in &lines[s.start..s.end] {
            if cols(line) <= from {
                cells.push(None);
                continue;
            }
            let (_, seg, after) = split_cols(line, from, to);
            if is_rule(line) {
                cells.push(Some((String::new(), Some(seg.chars().find(|c| is_dash(*c)).unwrap_or('-')), false, false)));
                continue;
            }
            // The padding goes first (psql centres a header over the whole
            // column), so a header keeps its name.
            let lead = seg.len() - seg.trim_start().len();
            let (value, was_cut) = cut(seg.trim(), CELL_CHARS);
            any |= was_cut;
            cells.push(Some((format!("{}{value}", " ".repeat(lead.min(1))), None, !after.is_empty(), was_cut)));
        }
        // The column is as wide as its widest value that wasn't cut (the
        // header keeps its name; a NULL row isn't padded to 500 spaces). A
        // cut value runs past it, so later columns on its row are out of
        // line; `|` still separates them.
        let width = cells.iter().flatten().filter(|c| c.1.is_none() && !c.3).map(|c| cols(&c.0) + 1).max().unwrap_or(1).min(to - from);
        for (line, cell) in lines[s.start..s.end].iter_mut().zip(cells) {
            let Some((text, rule, more, was_cut)) = cell else { continue };
            let (before, _, after) = split_cols(line, from, to);
            let mid = if let Some(dash) = rule {
                dash.to_string().repeat(width)
            } else if more && was_cut {
                misaligned = true;
                // One space before the next column (SQL*Plus's separator
                // already is one).
                if after.starts_with(' ') { text } else { format!("{text} ") }
            } else if more {
                // A column with more after it is padded to the new width.
                format!("{text}{}", " ".repeat(width.saturating_sub(cols(&text))))
            } else {
                text
            };
            *line = format!("{before}{mid}{after}");
        }
    }
    (any, misaligned)
}

/// [`Block::agent_output`] for `lines`; `rows`: the result's row count,
/// when the block has one.
pub fn agent_output(lines: &[&str], rows: Option<usize>, max_lines: usize) -> AgentOutput {
    let total = lines.len();
    let found = sections(lines);
    let mut text: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
    let mut cut_values = false;
    // A cut row out of line, in a table with `|` between its columns (psql,
    // mysql) or with spaces only (SQL*Plus).
    let (mut barred, mut spaced) = (false, false);
    for s in &found {
        let (cut, off) = narrow(&mut text, s);
        cut_values |= cut;
        if off {
            if has_bars(&text[s.start..s.end]) {
                barred = true;
            } else {
                spaced = true;
            }
        }
    }
    // Long lines outside the tables.
    for (k, line) in text.iter_mut().enumerate() {
        if !found.iter().any(|s| (s.start..s.end).contains(&k)) {
            let (l, c) = cut(line, LINE_CHARS);
            cut_values |= c;
            *line = l;
        }
    }
    let mut notes: Vec<String> = Vec::new();
    let mut truncated = cut_values;
    if total > max_lines && max_lines > 0 {
        truncated = true;
        // The footer: the lines after the last table, up to 3.
        let after = found.last().map_or(total, |s| s.end);
        let footer: Vec<usize> = (after..total).filter(|k| !text[*k].trim().is_empty()).collect();
        let footer = &footer[footer.len().saturating_sub(3)..];
        let head = max_lines.saturating_sub(footer.len() + 1).max(1);
        let shown_rows = found.iter().map(|s| (s.rows_from..s.end).filter(|k| *k < head && !is_rule(lines[*k])).count()).sum::<usize>();
        let all_rows = rows.unwrap_or_else(|| found.iter().map(|s| (s.rows_from..s.end).filter(|k| !is_rule(lines[*k])).count()).sum());
        let mut kept: Vec<String> = text[..head.min(total)].to_vec();
        kept.push("…".into());
        kept.extend(footer.iter().filter(|k| **k >= head).map(|k| text[*k].clone()));
        text = kept;
        notes.push(if found.is_empty() {
            format!("showing the first {head} of {total} lines")
        } else {
            format!("showing {shown_rows} of {all_rows} rows; add LIMIT/OFFSET to the query, or export the result")
        });
    }
    if cut_values {
        notes.push(CUT_NOTE.to_string());
    }
    if barred {
        notes.push(MISALIGNED_NOTE.to_string());
    }
    if spaced {
        notes.push(MISALIGNED_SPACED_NOTE.to_string());
    }
    AgentOutput { text: text.join("\n"), lines: total, truncated, note: (!notes.is_empty()).then(|| notes.join("; ")), ran_as: Vec::new() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::Table;
    use jnana_db::{Column, Engine, Outcome, ResultSet, StatementKind, StatementResult};

    /// A block as the terminal records a result: the console's own lines
    /// (psql's box rules, centred headers), as `take_result` adds them.
    fn real_block(engine: Engine, sql: &str, column: &str, values: Vec<String>) -> Block {
        let rows = ResultSet { columns: vec![Column::new(column, "text")], cells: values.into_iter().map(|v| Some(v.into())).collect(), truncated: false };
        let table = Table::from_result(&rows);
        let r = StatementResult {
            sql: sql.into(),
            outcome: Outcome::Rows(rows),
            elapsed: std::time::Duration::ZERO,
            error_kind: None,
            note: None,
            kind: StatementKind::Read,
            warnings: 0,
            sent: None,
        };
        let mut b = Block::new(1, "shop=>".into(), sql.into());
        let mut prev = None;
        // Jnana's defaults, as a new tab starts (psql's unicode lines).
        let console = jnana_db::console::Console::new_with(engine, &jnana_db::console::ConsoleDefaults::jnana(engine));
        for l in console.format_lines(&r, false) {
            let role = l.role;
            b.lines.push(crate::messages::result_line(l, false, prev));
            prev = Some(role);
        }
        b.table = Some(table);
        b
    }

    #[test]
    fn a_real_psql_block_of_2000_rows_keeps_its_footer() {
        let b = real_block(Engine::Postgres, "SELECT generate_series(1, 2000) AS n", "n", (1..=2000).map(|i| i.to_string()).collect());
        assert!(b.lines.iter().any(|l| l.text.contains('─')), "psql's rule is a box line: {:?}", b.lines[1].text);
        let out = b.agent_output(200);
        let got: Vec<&str> = out.text.split('\n').collect();
        assert_eq!(got.len(), 200);
        assert_eq!(got.last().map(|l| l.trim()), Some("(2000 rows)"), "the footer stays");
        assert_eq!(got[got.len() - 2], "…");
        let note = out.note.expect("a note");
        assert!(note.starts_with("showing ") && note.contains(" of 2000 rows; add LIMIT/OFFSET"), "{note}");
    }

    #[test]
    fn a_real_psql_wide_value_keeps_its_column_name() {
        let b = real_block(Engine::Postgres, "SELECT repeat('x', 5000) AS long_text", "long_text", vec!["x".repeat(5000)]);
        let out = b.agent_output(200);
        let got: Vec<&str> = out.text.split('\n').collect();
        assert_eq!(got[0].trim(), "long_text", "the header keeps its name: {:?}", &got[0][..got[0].len().min(80)]);
        assert!(got[0].len() <= CELL_CHARS + 20);
        assert!(got[1].chars().all(|c| c == '─') && got[1].chars().count() <= CELL_CHARS + 20, "the box rule shrinks");
        assert!(got[2].ends_with("…(5000 chars)"), "{}", &got[2][got[2].len() - 30..]);
        assert_eq!(got[3].trim(), "(1 row)");
    }

    #[test]
    fn an_emoji_takes_two_columns_when_a_column_is_cut() {
        // psql box table: a narrow emoji column before a wide one.
        let long = "z".repeat(800);
        let header = format!(" e  │ {:<800}", "v");
        let rule = format!("────┼{}", "─".repeat(801));
        let row = format!(" 😀 │ {long}");
        let lines = [header.as_str(), rule.as_str(), row.as_str(), "(1 row)"];
        let out = agent_output(&lines, Some(1), 200);
        let got: Vec<&str> = out.text.split('\n').collect();
        assert_eq!(got[2], format!(" 😀 │ {}…(800 chars)", "z".repeat(CELL_CHARS)), "the cut starts after the bar");
        assert!(got[0].starts_with(" e  │ v"));
    }

    fn psql_series(n: usize) -> Vec<String> {
        let mut v = vec![" generate_series ".to_string(), "-----------------".to_string()];
        v.extend((1..=n).map(|i| format!("{i:>16}")));
        v.push(format!("({n} rows)"));
        v
    }

    #[test]
    fn a_long_result_keeps_its_footer_and_says_how_much_shows() {
        let lines = psql_series(2000);
        let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
        let out = agent_output(&refs, Some(2000), 200);
        let got: Vec<&str> = out.text.split('\n').collect();
        assert_eq!(got.len(), 200, "at most the limit");
        assert_eq!(got.last(), Some(&"(2000 rows)"), "the footer stays");
        assert_eq!(got[got.len() - 2], "…");
        assert_eq!(got[0], " generate_series ");
        assert_eq!(out.lines, 2003);
        assert!(out.truncated);
        assert_eq!(out.note.as_deref(), Some("showing 196 of 2000 rows; add LIMIT/OFFSET to the query, or export the result"));
    }

    #[test]
    fn a_short_result_is_as_the_terminal_shows_it() {
        let lines = psql_series(3);
        let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
        let out = agent_output(&refs, Some(3), 200);
        assert_eq!(out.text, lines.join("\n"));
        assert!(!out.truncated);
        assert_eq!(out.note, None);
    }

    #[test]
    fn a_wide_value_is_cut_and_its_padding_and_rule_shrink() {
        let x = "x".repeat(5000);
        let header = format!("{:^5002}", "repeat");
        let rule = "-".repeat(5002);
        let row = format!(" {x}");
        let lines = [header.as_str(), rule.as_str(), row.as_str(), "(1 row)"];
        let out = agent_output(&lines, Some(1), 200);
        assert!(out.text.len() < 1600, "not 15 000 characters: {}", out.text.len());
        let got: Vec<&str> = out.text.split('\n').collect();
        assert_eq!(got[2], format!(" {}…(5000 chars)", "x".repeat(CELL_CHARS)));
        assert!(got[1].chars().all(|c| c == '-') && got[1].len() <= CELL_CHARS + 20, "the rule shrinks: {}", got[1].len());
        assert!(got[0].trim() == "repeat" && got[0].len() <= CELL_CHARS + 20, "the header's padding shrinks: {}", got[0].len());
        assert_eq!(got[3], "(1 row)");
        assert!(out.truncated);
        assert_eq!(out.note.as_deref(), Some(CUT_NOTE));
        assert!(CUT_NOTE.starts_with(&format!("values longer than {CELL_CHARS} characters")));
    }

    #[test]
    fn a_cut_middle_column_isn_t_padded_and_says_its_rows_are_out_of_line() {
        let long = "y".repeat(900);
        let header = format!(" id | {:<900} | n ", "v");
        let rule = format!("----+{}+---", "-".repeat(902));
        let row = format!("  1 | {long} | 7");
        let null = format!("  2 | {:<900} | 8", "(null)");
        let lines = [header.as_str(), rule.as_str(), row.as_str(), null.as_str(), "(2 rows)"];
        let out = agent_output(&lines, Some(2), 200);
        let got: Vec<&str> = out.text.split('\n').collect();
        let bar = |l: &str| l.char_indices().filter(|(_, c)| *c == '|' || *c == '+').map(|(i, _)| l[..i].chars().count()).collect::<Vec<_>>();
        assert_eq!(bar(got[0]), bar(got[1]), "header and rule split at the same places");
        assert_eq!(bar(got[0]), bar(got[3]), "and the NULL row, unpadded");
        assert_eq!(got[3], "  2 | (null) | 8");
        assert_eq!(got[2], format!("  1 | {}…(900 chars) | 7", "y".repeat(CELL_CHARS)), "the cut value runs past");
        assert_eq!(bar(got[2]).len(), 2, "its columns stay separated by |");
        assert_eq!(out.note.as_deref(), Some(format!("{CUT_NOTE}; {MISALIGNED_NOTE}").as_str()));
    }

    #[test]
    fn a_cut_sqlplus_clob_column_keeps_its_name_and_short_rows() {
        // SELECT id, big, ts: SQL*Plus columns split by spaces, a 3000-char
        // CLOB in the middle and a NULL row.
        let big = "x".repeat(3000);
        let header = format!("ID {:<3000} TS", "BIG");
        let rule = format!("-- {} ---------------------------------", "-".repeat(3000));
        let one = format!(" 1 {big} 2026-12-09 07:01:15.300313 +00:00");
        let two = format!(" 2 {:<3000} (null)", "(null)");
        let lines = [header.as_str(), rule.as_str(), one.as_str(), two.as_str(), "", "2 rows selected."];
        let out = agent_output(&lines, Some(2), 200);
        let got: Vec<&str> = out.text.split('\n').collect();
        assert!(got[0].starts_with("ID BIG") && got[0].ends_with(" TS"), "the column names stay: {}", got[0]);
        assert!(got[0].len() < 20 && got[3].len() < 30, "no 500-space padding: {:?}", got[3]);
        // Columns in characters (the cut marker's … is one).
        let col = |l: &str, at: Option<usize>| at.map(|i| l[..i].chars().count());
        let at = col(got[0], got[0].find("TS"));
        assert_eq!(col(got[3], got[3].rfind("(null)")), at, "the uncut rows stay under the header");
        assert_eq!(col(got[1], got[1].rfind(' ').map(|i| i + 1)), at, "and the rule");
        assert!(got[2].contains("…(3000 chars) 2026-12-09"), "the cut row runs past");
        // SQL*Plus has no | between columns: the note says so.
        assert_eq!(out.note.as_deref(), Some(format!("{CUT_NOTE}; {MISALIGNED_SPACED_NOTE}").as_str()));
        assert_eq!(MISALIGNED_SPACED_NOTE, "rows with a cut value are not aligned; read them by the column order");
    }

    #[test]
    fn a_cut_last_column_needs_no_alignment_note() {
        let lines = [" n | v ".to_string(), format!("---+{}", "-".repeat(902)), format!(" 1 | {}", "y".repeat(900)), "(1 row)".to_string()];
        let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
        assert_eq!(agent_output(&refs, Some(1), 200).note.as_deref(), Some(CUT_NOTE));
    }

    #[test]
    fn a_value_just_over_the_limit_stays_whole() {
        let v = "z".repeat(CELL_CHARS + 5);
        assert_eq!(cut(&v, CELL_CHARS), (v.clone(), false), "the marker would make it longer");
        let (c, was) = cut(&"z".repeat(CELL_CHARS + 50), CELL_CHARS);
        assert!(was && c.ends_with("…(550 chars)"));
    }

    #[test]
    fn long_output_without_a_table_says_how_many_lines_show() {
        let lines: Vec<String> = (0..300).map(|i| format!("NOTICE: {i}")).collect();
        let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
        let out = agent_output(&refs, None, 200);
        assert!(out.truncated);
        assert_eq!(out.text.split('\n').count(), 200);
        assert_eq!(out.note.as_deref(), Some("showing the first 199 of 300 lines"));
    }

    #[test]
    fn a_cut_mysql_column_says_columns_stay_separated_by_bars() {
        let border = format!("+----+{}+------+", "-".repeat(902));
        let header = format!("| id | {:<900} | n    |", "v");
        let row = format!("|  1 | {} | 7    |", "y".repeat(900));
        let lines = [border.as_str(), header.as_str(), border.as_str(), row.as_str(), border.as_str(), "1 row in set (0.00 sec)"];
        let out = agent_output(&lines, Some(1), 200);
        assert_eq!(out.note.as_deref(), Some(format!("{CUT_NOTE}; {MISALIGNED_NOTE}").as_str()));
    }

    #[test]
    fn mysql_and_sqlplus_footers_are_kept() {
        let mut my = vec!["+------+".to_string(), "| n    |".to_string(), "+------+".to_string()];
        my.extend((1..=500).map(|i| format!("| {i:<4} |")));
        my.push("+------+".into());
        my.push("500 rows in set (0.01 sec)".into());
        let refs: Vec<&str> = my.iter().map(String::as_str).collect();
        let out = agent_output(&refs, Some(500), 100);
        assert!(out.text.ends_with("…\n500 rows in set (0.01 sec)"), "{}", &out.text[out.text.len() - 60..]);
        assert!(out.note.as_deref().is_some_and(|n| n.starts_with("showing ") && n.contains(" of 500 rows")));
        let mut ora = vec!["         N".to_string(), "----------".to_string()];
        ora.extend((1..=500).map(|i| format!("{i:>10}")));
        ora.push(String::new());
        ora.push("500 rows selected.".into());
        let refs: Vec<&str> = ora.iter().map(String::as_str).collect();
        assert!(agent_output(&refs, Some(500), 100).text.ends_with("…\n500 rows selected."));
    }
}
