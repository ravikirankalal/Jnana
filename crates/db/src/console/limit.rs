//! Oracle has no `LIMIT`: a terminal statement that ends in one is sent with
//! the row-limiting clause Oracle 12c and later know instead
//! (`FETCH FIRST n ROWS ONLY`, `OFFSET m ROWS FETCH NEXT n ROWS ONLY`).
//! Only a top-level `LIMIT` at the end of a query, outside strings and
//! comments; the result says what ran (see [`oracle_limit`]).

/// A statement rewritten for Oracle: what is sent, and the note for the
/// result ("Ran as: … FETCH FIRST 10 ROWS ONLY (Oracle has no LIMIT)").
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Rewritten {
    pub sql: String,
    pub note: String,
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
    let sql = format!("{}{clause}{}", &sql[..start], &sql[end..]);
    Some(Rewritten { sql, note: format!("Ran as: … {clause} (Oracle has no LIMIT)") })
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
