//! A past block's statement in the editor's SQL colours (canvas 6.14,
//! variant D), with the clients' variables (`:var`, `&var`) laid over them,
//! cut into the statement's lines. Generic over the style, so it is tested
//! without a theme.

use std::ops::Range;

/// The variables in `sql`: psql's `:name`, `:'name'`, `:"name"`, SQL*Plus's
/// `&name` and `&&name`, and bind variables (`:name`, `:1`). Not inside
/// quotes or `--` comments, and not `::` casts or `:=`.
pub fn variables(sql: &str) -> Vec<Range<usize>> {
    let b = sql.as_bytes();
    let name = |i: usize| b.get(i).is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_');
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            q @ (b'\'' | b'"') => {
                i += 1;
                while i < b.len() && b[i] != q {
                    i += 1;
                }
                i += 1;
            }
            b'-' if b.get(i + 1) == Some(&b'-') => {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            }
            b':' if b.get(i + 1) == Some(&b':') => i += 2,
            b':' if matches!(b.get(i + 1), Some(b'\'' | b'"')) => {
                // psql's :'name' / :"name": the quotes are part of it.
                let q = b[i + 1];
                let mut j = i + 2;
                while name(j) {
                    j += 1;
                }
                if j > i + 2 && b.get(j) == Some(&q) {
                    out.push(i..j + 1);
                    i = j + 1;
                } else {
                    i += 1;
                }
            }
            c @ (b':' | b'&') => {
                let start = i;
                let mut j = i + 1;
                if c == b'&' && b.get(j) == Some(&b'&') {
                    j += 1;
                }
                let from = j;
                while name(j) {
                    j += 1;
                }
                if j > from {
                    out.push(start..j);
                }
                i = j.max(i + 1);
            }
            _ => i += 1,
        }
    }
    out
}

/// The words of each transaction-control statement alone on a line
/// (`commit;`, `ROLLBACK WORK;`, `begin;`, `start transaction;`, `end;`,
/// a `-- who · when` comment after it allowed). The grammar reads COMMIT
/// and ROLLBACK only as the end of a BEGIN … block: an end of a
/// transaction begun earlier (Autocommit off, then the end joined to the
/// write's block, QA Run 5 C10) would otherwise be drawn plain while the
/// same end after a BEGIN is a keyword (C8). Laid over in the keyword
/// style, both read alike.
pub fn txn_control_words(sql: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut start = 0;
    for line in sql.split('\n') {
        let code = line.split("--").next().unwrap_or_default().trim_end();
        let code = code.strip_suffix(';').unwrap_or(code);
        let words: Vec<(usize, &str)> = code.split_ascii_whitespace().map(|w| (w.as_ptr() as usize - line.as_ptr() as usize, w)).collect();
        let upper: Vec<String> = words.iter().map(|(_, w)| w.to_ascii_uppercase()).collect();
        let upper: Vec<&str> = upper.iter().map(String::as_str).collect();
        let control = matches!(
            upper.as_slice(),
            ["COMMIT" | "ROLLBACK" | "BEGIN" | "END"] | ["COMMIT" | "ROLLBACK" | "BEGIN" | "END", "WORK" | "TRANSACTION"] | ["START", "TRANSACTION"]
        );
        if control {
            out.extend(words.iter().map(|(at, w)| start + at..start + at + w.len()));
        }
        start += line.len() + 1;
    }
    out
}

/// The double-quoted identifiers in `sql` (`"Customer Id"`), which the
/// grammar reads as literals and colours by guesswork: they stay in ink
/// (Phase 18 QA T10). MySQL's `"x"` is a string and keeps its colour.
pub fn quoted_idents(sql: &str, engine: jnana_db::Engine) -> Vec<Range<usize>> {
    jnana_db::sql::tokenize(sql, engine)
        .into_iter()
        .filter(|t| t.kind == jnana_db::sql::TokenKind::QuotedIdent && sql[t.start..].starts_with('"'))
        .map(|t| t.start..t.end)
        .collect()
}

/// A part of a JSON value, for Colour results.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JsonPart {
    /// `"key":` (muted).
    Key,
    /// `{ } [ ] ,` (faint).
    Punct,
    Number,
    /// `true` / `false`.
    Bool,
}

/// The coloured parts of a JSON value as a client printed it (possibly
/// cut, padded or not valid JSON at all: it never fails). Strings that
/// aren't keys and `null` stay plain.
pub fn json_parts(s: &str) -> Vec<(Range<usize>, JsonPart)> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'"' => {
                let start = i;
                i += 1;
                while i < b.len() && b[i] != b'"' {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
                i = (i + 1).min(b.len());
                let mut j = i;
                while j < b.len() && b[j] == b' ' {
                    j += 1;
                }
                if b.get(j) == Some(&b':') {
                    out.push((start..j + 1, JsonPart::Key));
                    i = j + 1;
                }
            }
            b'{' | b'}' | b'[' | b']' | b',' => {
                out.push((i..i + 1, JsonPart::Punct));
                i += 1;
            }
            c if c == b'-' || c.is_ascii_digit() => {
                let start = i;
                i += 1;
                while i < b.len() && (b[i].is_ascii_digit() || matches!(b[i], b'.' | b'e' | b'E' | b'+' | b'-')) {
                    i += 1;
                }
                if b[start..i].iter().any(u8::is_ascii_digit) {
                    out.push((start..i, JsonPart::Number));
                }
            }
            b't' if s[i..].starts_with("true") => {
                out.push((i..i + 4, JsonPart::Bool));
                i += 4;
            }
            b'f' if s[i..].starts_with("false") => {
                out.push((i..i + 5, JsonPart::Bool));
                i += 5;
            }
            _ => i += 1,
        }
    }
    out
}

/// `base` (sorted, not overlapping) with `extra` laid over it in `style`:
/// the result is sorted and not overlapping, as `StyledText` wants.
pub fn overlay<T: Clone>(base: &[(Range<usize>, T)], extra: &[Range<usize>], style: T) -> Vec<(Range<usize>, T)> {
    let mut out: Vec<(Range<usize>, T)> = Vec::new();
    for (r, s) in base {
        let mut pieces = vec![r.clone()];
        for e in extra {
            pieces = pieces
                .into_iter()
                .flat_map(|p| {
                    if e.end <= p.start || e.start >= p.end {
                        vec![p]
                    } else {
                        [p.start..e.start.max(p.start), e.end.min(p.end)..p.end].into_iter().filter(|x| !x.is_empty()).collect()
                    }
                })
                .collect();
        }
        out.extend(pieces.into_iter().map(|p| (p, s.clone())));
    }
    out.extend(extra.iter().map(|e| (e.clone(), style.clone())));
    out.sort_by_key(|(r, _)| r.start);
    out
}

/// The styles of the line at byte range `line`, relative to its start.
pub fn slice<T: Clone>(ranges: &[(Range<usize>, T)], line: Range<usize>) -> Vec<(Range<usize>, T)> {
    ranges
        .iter()
        .filter_map(|(r, s)| {
            let (start, end) = (r.start.max(line.start), r.end.min(line.end));
            (start < end).then(|| (start - line.start..end - line.start, s.clone()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts<'a>(sql: &'a str) -> Vec<&'a str> {
        variables(sql).into_iter().map(|r| &sql[r]).collect()
    }

    #[test]
    fn variables_are_found_outside_quotes_and_casts() {
        assert_eq!(texts("select * from t where id = :id and x = &&cid"), [":id", "&&cid"]);
        assert_eq!(texts("select :'name', :\"tbl\", :1"), [":'name'", ":\"tbl\"", ":1"]);
        assert_eq!(texts("select '1'::int, ':nope', a && b -- :not"), Vec::<&str>::new());
        assert_eq!(texts("x := 1; select &cid from dual"), ["&cid"]);
    }

    #[test]
    fn a_transaction_end_alone_on_its_line_is_found() {
        let words = |sql: &str| txn_control_words(sql).into_iter().map(|r| sql[r].to_string()).collect::<Vec<_>>();
        assert_eq!(words("update t set a = 1 where id = 1;\ncommit;  -- sent by Qa21Bot · 18:43:13"), ["commit"]);
        assert_eq!(words("begin;\nupdate t set a = 1;\nCOMMIT;"), ["begin", "COMMIT"]);
        assert_eq!(words("  rollback work;\nstart transaction;"), ["rollback", "work", "start", "transaction"]);
        assert_eq!(words("select commit from t;\n-- commit;\ncommit_log;"), Vec::<String>::new(), "a column, a comment, a name");
    }

    #[test]
    fn every_double_quoted_identifier_is_found_and_no_string() {
        use jnana_db::Engine;
        let sql = "SELECT \"id\" AS \"Customer Id\", 'it''s' FROM \"customers\"";
        let q: Vec<&str> = quoted_idents(sql, Engine::Postgres).into_iter().map(|r| &sql[r]).collect();
        assert_eq!(q, ["\"id\"", "\"Customer Id\"", "\"customers\""]);
        assert!(quoted_idents("select \"text\"", Engine::MySql).is_empty(), "MySQL's \"x\" is a string");
    }

    #[test]
    fn json_keys_punctuation_numbers_and_booleans() {
        let s = r#"{"tier": "gold", "n": -1.5, "ok": true, "tags": [1,null]}"#;
        let parts: Vec<(&str, JsonPart)> = json_parts(s).into_iter().map(|(r, p)| (&s[r], p)).collect();
        assert_eq!(
            parts,
            [
                ("{", JsonPart::Punct),
                ("\"tier\":", JsonPart::Key),
                (",", JsonPart::Punct),
                ("\"n\":", JsonPart::Key),
                ("-1.5", JsonPart::Number),
                (",", JsonPart::Punct),
                ("\"ok\":", JsonPart::Key),
                ("true", JsonPart::Bool),
                (",", JsonPart::Punct),
                ("\"tags\":", JsonPart::Key),
                ("[", JsonPart::Punct),
                ("1", JsonPart::Number),
                (",", JsonPart::Punct),
                ("]", JsonPart::Punct),
                ("}", JsonPart::Punct),
            ]
        );
        // Cut or not JSON: no panic.
        assert!(!json_parts(r#"{"a": "b\"#).is_empty());
        assert!(json_parts("plain - text").is_empty());
    }

    #[test]
    fn overlay_splits_the_base_and_stays_sorted() {
        let base = vec![(0..6, 'k'), (7..20, 's')];
        let out = overlay(&base, &[10..13], 'v');
        assert_eq!(out, vec![(0..6, 'k'), (7..10, 's'), (10..13, 'v'), (13..20, 's')]);
    }

    #[test]
    fn slice_cuts_and_shifts_to_the_line() {
        let ranges = vec![(0..6, 'k'), (5..12, 's')];
        assert_eq!(slice(&ranges, 4..10), vec![(0..2, 'k'), (1..6, 's')]);
        assert_eq!(slice(&ranges, 12..20), vec![]);
    }
}
