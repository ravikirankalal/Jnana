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
}

impl Block {
    /// The block's output as an agent reads it, at most `max_lines` lines
    /// (the footer and a "…" line among them).
    pub fn agent_output(&self, max_lines: usize) -> AgentOutput {
        let lines: Vec<&str> = self.lines.iter().filter(|l| !l.shown_only).map(|l| l.text.as_str()).collect();
        agent_output(&lines, self.table.as_ref().map(|t| t.rows.len()), max_lines)
    }
}

/// A rule under a header: dashes, with `+`, `|` or spaces between columns
/// (psql, mysql, SQL*Plus).
fn is_rule(line: &str) -> bool {
    let t = line.trim_end();
    t.chars().filter(|c| *c == '-').count() >= 3 && t.chars().all(|c| matches!(c, '-' | '+' | '|' | ' '))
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

/// The char ranges of the runs of `-` in a rule.
fn dash_runs(rule: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut from = None;
    for (k, c) in rule.chars().chain(std::iter::once(' ')).enumerate() {
        match (c == '-', from) {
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
    if n > max { (format!("{}…({n} chars)", value.chars().take(max).collect::<String>()), true) } else { (value.to_string(), false) }
}

/// Narrows a section's columns wider than [`CELL_CHARS`]; whether a value
/// was cut.
fn narrow(lines: &mut [String], s: &Section) -> bool {
    let mut any = false;
    // Right to left, so the columns to the left keep their places.
    for &(from, to) in s.columns.iter().rev().filter(|(a, b)| b - a > CELL_CHARS) {
        // What each line's cell becomes, then the column's new width.
        let mut cells: Vec<Option<(String, bool, bool)>> = Vec::with_capacity(s.end - s.start);
        for line in &lines[s.start..s.end] {
            let chars: Vec<char> = line.chars().collect();
            if chars.len() <= from {
                cells.push(None);
                continue;
            }
            let seg: String = chars[from..to.min(chars.len())].iter().collect();
            if is_rule(line) {
                cells.push(Some((String::new(), true, false)));
                continue;
            }
            let lead = seg.len() - seg.trim_start().len();
            let (value, was_cut) = cut(seg.trim(), CELL_CHARS);
            any |= was_cut;
            cells.push(Some((format!("{}{value}", " ".repeat(lead.min(1))), false, to < chars.len())));
        }
        let width = cells.iter().flatten().filter(|c| !c.1).map(|c| c.0.chars().count() + 1).max().unwrap_or(1).min(to - from);
        for (line, cell) in lines[s.start..s.end].iter_mut().zip(cells) {
            let Some((text, rule, more)) = cell else { continue };
            let chars: Vec<char> = line.chars().collect();
            let before: String = chars[..from].iter().collect();
            let after: String = chars[to.min(chars.len())..].iter().collect();
            let mid = if rule {
                "-".repeat(width)
            } else if more {
                // A column with more after it is padded to the new width.
                format!("{text}{}", " ".repeat(width.saturating_sub(text.chars().count())))
            } else {
                text
            };
            *line = format!("{before}{mid}{after}");
        }
    }
    any
}

/// [`Block::agent_output`] for `lines`; `rows`: the result's row count,
/// when the block has one.
pub fn agent_output(lines: &[&str], rows: Option<usize>, max_lines: usize) -> AgentOutput {
    let total = lines.len();
    let found = sections(lines);
    let mut text: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
    let mut cut_values = false;
    for s in &found {
        cut_values |= narrow(&mut text, s);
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
        notes.push(format!("values longer than {CELL_CHARS} characters are cut, marked …(N chars)"));
    }
    AgentOutput { text: text.join("\n"), lines: total, truncated, note: (!notes.is_empty()).then(|| notes.join("; ")) }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(out.note.as_deref(), Some("values longer than 500 characters are cut, marked …(N chars)"));
    }

    #[test]
    fn a_wide_middle_column_keeps_the_columns_after_it_aligned() {
        let long = "y".repeat(900);
        let header = format!(" id | {:<900} | n ", "v");
        let rule = format!("----+{}+---", "-".repeat(902));
        let row = format!("  1 | {long} | 7");
        let lines = [header.as_str(), rule.as_str(), row.as_str(), "(1 row)"];
        let out = agent_output(&lines, Some(1), 200);
        let got: Vec<&str> = out.text.split('\n').collect();
        let bar = |l: &str| l.char_indices().filter(|(_, c)| *c == '|' || *c == '+').map(|(i, _)| l[..i].chars().count()).collect::<Vec<_>>();
        assert_eq!(bar(got[0]), bar(got[2]), "header and row split at the same places");
        assert_eq!(bar(got[0]), bar(got[1]), "and the rule");
        assert!(got[2].ends_with("| 7"));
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
