//! Oracle has no `LIMIT`: a statement the user runs (in a terminal or a
//! query tab, never one Jnana writes) that ends in one is sent with the
//! row-limiting clause Oracle 12c and later know instead
//! (`FETCH FIRST n ROWS ONLY`, `OFFSET m ROWS FETCH NEXT n ROWS ONLY`).
//! Only a top-level `LIMIT` at the end of a query, outside strings and
//! comments; the result says what ran (see [`oracle_limit`]).

/// How a rewrite's note starts: it says how the statement was sent, not
/// that anything drifted (Activity gives it a muted note, not a warning).
pub(crate) const RAN_AS: &str = "Ran as: ";

/// A statement rewritten for Oracle: what is sent, and the note for the
/// result ("Ran as: … FETCH FIRST 10 ROWS ONLY (Oracle has no LIMIT)").
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Rewritten {
    pub sql: String,
    pub note: String,
    /// Byte offsets: where the LIMIT clause starts (the same in both
    /// texts), where it ends in the typed text, where its replacement ends
    /// in the sent one.
    start: usize,
    typed_end: usize,
    sent_end: usize,
}

impl Rewritten {
    /// A byte offset in the sent text, as one in the typed text: before the
    /// clause unchanged, inside it the clause's start, after it shifted.
    fn typed_offset(&self, sent: usize) -> usize {
        if sent < self.start {
            sent
        } else if sent < self.sent_end {
            self.start
        } else {
            sent - self.sent_end + self.typed_end
        }
    }

    /// The server's error for the sent text, with every "line L, column C"
    /// it names moved to the same place in the typed text (`typed`), and
    /// never past the end of a typed line.
    pub(crate) fn map_error(&self, error: &str, typed: &str) -> String {
        let lower = error.to_ascii_lowercase();
        let mut out = String::with_capacity(error.len());
        let mut copied = 0;
        let mut from = 0;
        while let Some(i) = lower[from..].find("line ").map(|i| i + from) {
            from = i + 5;
            let Some((line, column, end)) = line_column(&lower, from) else { continue };
            let sent = offset_of(&self.sql, line, column);
            let (l, c) = line_column_of(typed, self.typed_offset(sent));
            out.push_str(&error[copied..i]);
            // "line" as the server cased it.
            out.push_str(&format!("{} {l}, column {c}", &error[i..i + 4]));
            copied = end;
            from = end;
        }
        out.push_str(&error[copied..]);
        out
    }
}

/// "L, column C" at `at` in `lower`: line, column, and the end offset.
fn line_column(lower: &str, at: usize) -> Option<(usize, usize, usize)> {
    let digits = |s: usize| -> Option<(usize, usize)> {
        let n = lower[s..].bytes().take_while(u8::is_ascii_digit).count();
        (n > 0).then(|| (lower[s..s + n].parse().unwrap_or(0), s + n))
    };
    let (line, i) = digits(at)?;
    let rest = lower[i..].strip_prefix(", column ")?;
    let (column, end) = digits(lower.len() - rest.len())?;
    Some((line, column, end))
}

/// The byte offset of 1-based `line` and `column` (in characters) in `text`,
/// at most its end.
fn offset_of(text: &str, line: usize, column: usize) -> usize {
    let mut start = 0;
    for _ in 1..line.max(1) {
        match text[start..].find('\n') {
            Some(i) => start += i + 1,
            None => return text.len(),
        }
    }
    let line_text = &text[start..text[start..].find('\n').map_or(text.len(), |i| start + i)];
    start + line_text.char_indices().nth(column.saturating_sub(1)).map_or(line_text.len(), |(i, _)| i)
}

/// The 1-based line and column of byte `offset` in `text`, the column no
/// further than the line's last character.
fn line_column_of(text: &str, offset: usize) -> (usize, usize) {
    let offset = offset.min(text.len());
    let before = &text[..offset];
    let line = before.matches('\n').count() + 1;
    let line_start = before.rfind('\n').map_or(0, |i| i + 1);
    let line_len = text[line_start..].split('\n').next().unwrap_or_default().chars().count();
    let column = before[line_start..].chars().count() + 1;
    (line, column.min(line_len.max(1)))
}

/// `sql` with a trailing top-level `LIMIT n`, `LIMIT n OFFSET m` or
/// `LIMIT m, n` turned into Oracle's row-limiting clause; `None` when there
/// is none, the statement is not a query, or the server is older than 12c
/// (`major`: the server's major version, when known).
pub(crate) fn oracle_limit(sql: &str, major: Option<u32>) -> Option<Rewritten> {
    if major.is_some_and(|m| m < 12) {
        return None;
    }
    let words = top_level_words(sql);
    let first = words.first()?;
    if !matches!(first.text.to_ascii_uppercase().as_str(), "SELECT" | "WITH") {
        return None;
    }
    let n = words.len();
    let num = |w: &Word| w.text.bytes().all(|b| b.is_ascii_digit()) && !w.text.is_empty();
    let kw = |w: &Word, k: &str| w.text.eq_ignore_ascii_case(k);
    // LIMIT n | LIMIT n OFFSET m | LIMIT m , n
    let (at, count, offset, end) = if n >= 4 && kw(&words[n - 4], "LIMIT") && num(&words[n - 3]) && kw(&words[n - 2], "OFFSET") && num(&words[n - 1]) {
        (n - 4, &words[n - 3], Some(&words[n - 1]), words[n - 1].end)
    } else if n >= 4 && kw(&words[n - 4], "LIMIT") && num(&words[n - 3]) && words[n - 2].text == "," && num(&words[n - 1]) {
        (n - 4, &words[n - 1], Some(&words[n - 3]), words[n - 1].end)
    } else if n >= 2 && kw(&words[n - 2], "LIMIT") && num(&words[n - 1]) {
        (n - 2, &words[n - 1], None, words[n - 1].end)
    } else {
        return None;
    };
    if at == 0 {
        return None;
    }
    let clause = match offset {
        Some(m) => format!("OFFSET {} ROWS FETCH NEXT {} ROWS ONLY", m.text, count.text),
        None => format!("FETCH FIRST {} ROWS ONLY", count.text),
    };
    let start = words[at].start;
    let sent_end = start + clause.len();
    let note = format!("{RAN_AS}… {clause} (Oracle has no LIMIT)");
    let sql = format!("{}{clause}{}", &sql[..start], &sql[end..]);
    Some(Rewritten { sql, note, start, typed_end: end, sent_end })
}

/// The major version in a server version string ("Oracle 19.0.0.0.0" → 19).
pub(crate) fn major_version(version: &str) -> Option<u32> {
    let digits = version.trim_start_matches(|c: char| !c.is_ascii_digit());
    let end = digits.find(|c: char| !c.is_ascii_digit()).unwrap_or(digits.len());
    digits[..end].parse().ok()
}

struct Word<'a> {
    text: &'a str,
    start: usize,
    end: usize,
}

/// The words, numbers and commas at parenthesis depth 0, skipping strings
/// ('…', q'[…]', "…") and comments (-- and /* */).
fn top_level_words(sql: &str) -> Vec<Word<'_>> {
    let b = sql.as_bytes();
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        match c {
            b'-' if b.get(i + 1) == Some(&b'-') => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if b.get(i + 1) == Some(&b'*') => {
                i += 2;
                while i < b.len() && !(b[i] == b'*' && b.get(i + 1) == Some(&b'/')) {
                    i += 1;
                }
                i += 2;
            }
            b'q' | b'Q' if b.get(i + 1) == Some(&b'\'') && i + 2 < b.len() => {
                let open = b[i + 2];
                let close = match open {
                    b'[' => b']',
                    b'(' => b')',
                    b'{' => b'}',
                    b'<' => b'>',
                    other => other,
                };
                i += 3;
                while i < b.len() && !(b[i] == close && b.get(i + 1) == Some(&b'\'')) {
                    i += 1;
                }
                i += 2;
                if depth == 0 {
                    out.push(Word { text: "'", start: i.min(b.len()), end: i.min(b.len()) });
                }
            }
            b'\'' | b'"' => {
                let start = i;
                i += 1;
                loop {
                    if i >= b.len() {
                        break;
                    }
                    if b[i] == c {
                        if b.get(i + 1) == Some(&c) {
                            i += 2;
                            continue;
                        }
                        i += 1;
                        break;
                    }
                    i += 1;
                }
                if depth == 0 {
                    out.push(Word { text: &sql[start..start + 1], start, end: i.min(b.len()) });
                }
            }
            b'(' => {
                depth += 1;
                i += 1;
            }
            b')' => {
                depth = depth.saturating_sub(1);
                i += 1;
                if depth == 0 {
                    out.push(Word { text: ")", start: i - 1, end: i });
                }
            }
            _ if c.is_ascii_alphanumeric() || c == b'_' || c == b'$' || c == b'#' || c >= 0x80 => {
                let start = i;
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || b[i] == b'$' || b[i] == b'#' || b[i] >= 0x80) {
                    i += 1;
                }
                if depth == 0 {
                    out.push(Word { text: &sql[start..i], start, end: i });
                }
            }
            _ if c.is_ascii_whitespace() => i += 1,
            _ => {
                if depth == 0 {
                    out.push(Word { text: &sql[i..i + 1], start: i, end: i + 1 });
                }
                i += 1;
            }
        }
    }
    // A terminator typed with the statement is not a word of it.
    while out.last().is_some_and(|w| w.text == ";" || w.text == "/") {
        out.pop();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sent(sql: &str) -> Option<String> {
        oracle_limit(sql, Some(23)).map(|r| r.sql)
    }

    #[test]
    fn limit_becomes_fetch_first() {
        let r = oracle_limit("select * from t limit 10", Some(19)).expect("rewritten");
        assert_eq!(r.sql, "select * from t FETCH FIRST 10 ROWS ONLY");
        assert_eq!(r.note, "Ran as: … FETCH FIRST 10 ROWS ONLY (Oracle has no LIMIT)");
        assert_eq!(sent("SELECT id FROM t ORDER BY id LIMIT 5;").as_deref(), Some("SELECT id FROM t ORDER BY id FETCH FIRST 5 ROWS ONLY;"));
        assert_eq!(sent("select * from t limit 10 -- top ten").as_deref(), Some("select * from t FETCH FIRST 10 ROWS ONLY -- top ten"));
        assert_eq!(
            sent("with x as (select 1 a from dual) select * from x limit 3").as_deref(),
            Some("with x as (select 1 a from dual) select * from x FETCH FIRST 3 ROWS ONLY")
        );
    }

    #[test]
    fn limit_with_offset() {
        assert_eq!(sent("select * from t limit 10 offset 20").as_deref(), Some("select * from t OFFSET 20 ROWS FETCH NEXT 10 ROWS ONLY"));
        assert_eq!(sent("select * from t LIMIT 20, 10").as_deref(), Some("select * from t OFFSET 20 ROWS FETCH NEXT 10 ROWS ONLY"));
        assert_eq!(
            oracle_limit("select * from t limit 10 offset 20", None).map(|r| r.note).as_deref(),
            Some("Ran as: … OFFSET 20 ROWS FETCH NEXT 10 ROWS ONLY (Oracle has no LIMIT)")
        );
    }

    #[test]
    fn error_positions_map_to_the_typed_text() {
        let typed = "select nope\nfrom t\nlimit 10";
        let r = oracle_limit(typed, Some(23)).expect("rewritten");
        assert_eq!(r.sql, "select nope\nfrom t\nFETCH FIRST 10 ROWS ONLY");
        // Before the clause: unchanged.
        assert_eq!(r.map_error("ORA-06550: line 1, column 8:\nPLS-00201", typed), "ORA-06550: line 1, column 8:\nPLS-00201");
        // Inside the replacement (column 20 of "FETCH FIRST 10 ROWS ONLY"): the
        // clause's start, never past the typed line.
        assert_eq!(r.map_error("ORA-00933: at line 3, column 20", typed), "ORA-00933: at line 3, column 1");
        // Past the end of the sent text: the typed text's last character.
        assert_eq!(r.map_error("Line 9, column 99", typed), "Line 3, column 8");
        // Text after the clause shifts back.
        let typed = "select * from t limit 5 -- x";
        let r = oracle_limit(typed, Some(23)).expect("rewritten");
        let sent_col = r.sql.find("--").unwrap() + 1;
        assert_eq!(r.map_error(&format!("line 1, column {sent_col}"), typed), format!("line 1, column {}", typed.find("--").unwrap() + 1));
        assert_eq!(r.map_error("ORA-00942: table or view does not exist", typed), "ORA-00942: table or view does not exist");
    }

    #[test]
    fn left_alone() {
        // A subquery's own LIMIT is not the statement's.
        assert_eq!(sent("select * from (select * from t limit 5) x"), None);
        assert_eq!(sent("select * from (select * from t limit 5) x where a = 1"), None);
        // In a string or a comment.
        assert_eq!(sent("select 'limit 10' from dual"), None);
        assert_eq!(sent("select * from t where note = 'x limit 10'"), None);
        assert_eq!(sent("select * from t /* limit 10 */"), None);
        assert_eq!(sent("select * from t -- limit 10"), None);
        assert_eq!(sent("select q'[ limit 10 ]' from dual"), None);
        // Not a query, not a number, a column named limit.
        assert_eq!(sent("delete from t limit 10"), None);
        assert_eq!(sent("select * from t limit :n"), None);
        assert_eq!(sent("select * from t limit all"), None);
        assert_eq!(sent("select limit from t"), None);
        assert_eq!(sent("select * from t fetch first 10 rows only"), None);
        // Servers older than 12c have no row-limiting clause.
        assert_eq!(oracle_limit("select * from t limit 10", Some(11)), None);
    }

    #[test]
    fn major_versions() {
        assert_eq!(major_version("Oracle 19.0.0.0.0"), Some(19));
        assert_eq!(major_version("Oracle 23.26.0.0.0"), Some(23));
        assert_eq!(major_version("Oracle 11.2.0.4.0"), Some(11));
        assert_eq!(major_version("Oracle"), None);
    }
}
