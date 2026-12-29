//! The MySQL client's `DELIMITER`: a line the client obeys and never sends,
//! and the statements it cuts a script into.
//!
//! Not here: splitting at `;` (`sql.rs`), where a compound statement ends
//! (`compound.rs`), the terminal's own client (`console/my.rs`).

use std::ops::Range;

use super::compound::Compound;
use super::{LexRules, lex, split_plain};

/// Whether `src` may hold a `DELIMITER` line at all.
pub(super) fn mentioned(src: &str) -> bool {
    src.as_bytes().windows(9).any(|w| w.eq_ignore_ascii_case(b"delimiter"))
}

/// The statements of `src` (which starts with the delimiter `;`), and the
/// delimiter in force at its end.
pub(super) fn split(src: &str, rules: &LexRules) -> (Vec<Range<usize>>, String) {
    let bytes = src.as_bytes();
    let line_end = |i: usize| src[i..].find('\n').map_or(src.len(), |p| i + p);
    let mut delimiter = ";".to_string();
    let mut out = Vec::new();
    let mut chunk = 0;
    // Statement text since the last delimiter: a command stands outside one.
    let mut open = false;
    let mut line_blank = true;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            line_blank |= b == b'\n';
            i += 1;
            continue;
        }
        if line_blank
            && !open
            && b.eq_ignore_ascii_case(&b'd')
            && let Some(next) = command(&src[i..line_end(i)])
        {
            cut(src, rules, chunk..i, &delimiter, &mut out);
            delimiter = next.to_string();
            i = line_end(i);
            chunk = i;
            continue;
        }
        line_blank = false;
        if delimiter != ";" && bytes[i..].starts_with(delimiter.as_bytes()) {
            cut(src, rules, chunk..i, &delimiter, &mut out);
            i += delimiter.len();
            chunk = i;
            open = false;
            continue;
        }
        let next = bytes.get(i + 1).copied();
        match b {
            b'\'' | b'"' | b'`' => {
                open = true;
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\\' && b != b'`' {
                        i += 2;
                        continue;
                    }
                    i += 1;
                    if bytes[i - 1] == b {
                        break;
                    }
                }
                i = i.min(bytes.len());
            }
            b'#' => i = line_end(i),
            b'-' if super::dash_comment(bytes, i, rules) => i = line_end(i),
            b'/' if next == Some(b'*') => {
                open |= super::is_executable_comment(&src[i..]);
                let end = src[i + 2..].find("*/").map_or(src.len(), |p| i + 2 + p + 2);
                // A comment over several lines leaves its last line blank so far.
                line_blank = src[i..end].contains('\n');
                i = end;
            }
            b';' if delimiter == ";" => {
                open = false;
                i += 1;
            }
            _ => {
                open = true;
                i += 1;
            }
        }
    }
    cut(src, rules, chunk..src.len(), &delimiter, &mut out);
    (out, delimiter)
}

/// The new delimiter, when `line` is a `DELIMITER x` command.
fn command(line: &str) -> Option<&str> {
    if !line.get(..9)?.eq_ignore_ascii_case("delimiter") {
        return None;
    }
    let rest = &line[9..];
    if !rest.starts_with([' ', '\t']) {
        return None;
    }
    let arg = rest.split_whitespace().next()?.trim_matches(|c| c == '\'' || c == '"');
    (!arg.is_empty()).then_some(arg)
}

/// The statements of one stretch ended by `delimiter`. Under another
/// delimiter `;` does not end a stored program or a compound statement, even
/// one whose end can't be told from its words; other statements written
/// together are still sent (and checked) one by one.
fn cut(src: &str, rules: &LexRules, chunk: Range<usize>, delimiter: &str, out: &mut Vec<Range<usize>>) {
    let at = chunk.start;
    let parts: Vec<Range<usize>> = split_plain(&src[chunk], rules).into_iter().map(|r| r.start + at..r.end + at).collect();
    let (Some(first), Some(last)) = (parts.first().cloned(), parts.last().cloned()) else { return };
    let whole = delimiter != ";" && parts.len() > 1 && {
        let statement = &src[first.clone()];
        let mut compound = Compound::default();
        for t in lex(statement, rules) {
            compound.read(t.kind, &statement[t.start..t.end]);
        }
        compound.is_compound()
    };
    if whole {
        out.push(first.start..last.end);
    } else {
        out.extend(parts);
    }
}
