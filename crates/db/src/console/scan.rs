//! Shared reading helpers for the console readers (`pg`, `my`, `ora`).

/// What the input is inside at its end (for the continuation prompt and
/// completeness).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Open {
    #[default]
    None,
    Single,
    Double,
    Backtick,
    Comment,
    /// psql `$tag$`.
    Dollar,
    /// psql: an unclosed parenthesis.
    Paren,
    /// SQL*Plus: a PL/SQL block waiting for `/`.
    Block,
}

/// How a statement ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum End {
    /// `;` (or the MySQL delimiter).
    Semicolon,
    /// `\g` / `go` (`expanded`: `\G`, `ego`).
    Go { expanded: bool },
    /// SQL*Plus `/` on its own line.
    Slash,
}

/// One piece of the input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Unit {
    /// A statement (terminator removed, trimmed). SQL*Plus `/` on an empty
    /// buffer has empty text: run the buffer.
    Sql { text: String, end: End },
    /// A client command line (trimmed); `before`: the SQL typed ahead of
    /// it, not yet terminated (psql, mysql).
    Command { text: String, before: String },
    /// SQL*Plus: a statement ended by a blank line or `.`: kept in the
    /// buffer, not run.
    Kept(String),
}

/// The result of reading an input.
#[derive(Debug, Clone, Default)]
pub(crate) struct Scan {
    pub units: Vec<Unit>,
    /// Text after the last complete unit (a statement still being typed).
    pub rest: String,
    pub open: Open,
    /// psql: the statements (as split) a `:var` was substituted into.
    pub substituted: Vec<String>,
}

/// `sql` upper-cased with runs of whitespace as one space, trimmed (for
/// keyword checks).
pub(crate) fn squash_upper(sql: &str) -> String {
    let mut out = String::with_capacity(sql.len());
    for w in sql.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&w.to_ascii_uppercase());
    }
    out
}

/// The first word of `s` and the rest (trimmed).
pub(crate) fn first_word(s: &str) -> (&str, &str) {
    let s = s.trim();
    match s.find(char::is_whitespace) {
        Some(i) => (&s[..i], s[i..].trim()),
        None => (s, ""),
    }
}

/// A command's arguments: split at whitespace, `'…'` and `"…"` kept as one
/// argument (quotes removed; `''` inside single quotes is one quote).
/// `quoted[i]` says argument i was quoted.
pub(crate) fn args(s: &str) -> Vec<Arg> {
    let mut out = Vec::new();
    let mut chars = s.chars().peekable();
    loop {
        while chars.peek().is_some_and(|c| c.is_whitespace()) {
            chars.next();
        }
        let Some(&c) = chars.peek() else { break };
        let mut text = String::new();
        let mut quoted = false;
        if c == '\'' || c == '"' {
            quoted = true;
            chars.next();
            while let Some(ch) = chars.next() {
                if ch == c {
                    if chars.peek() == Some(&c) {
                        chars.next();
                        text.push(c);
                        continue;
                    }
                    break;
                }
                text.push(ch);
            }
        } else {
            while let Some(&ch) = chars.peek() {
                if ch.is_whitespace() {
                    break;
                }
                text.push(ch);
                chars.next();
            }
        }
        out.push(Arg { text, quoted });
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Arg {
    pub text: String,
    pub quoted: bool,
}

/// Display width of `s` in a monospace terminal (wide East Asian
/// characters take two cells).
pub(crate) fn width(s: &str) -> usize {
    s.chars().map(char_width).sum()
}

fn char_width(c: char) -> usize {
    let u = c as u32;
    if u < 0x1100 {
        return 1;
    }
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

/// `s` padded with spaces to `w` cells (left-aligned).
pub(crate) fn pad_right(s: &str, w: usize) -> String {
    let n = width(s);
    let mut out = s.to_string();
    out.extend(std::iter::repeat_n(' ', w.saturating_sub(n)));
    out
}

/// `s` padded with spaces to `w` cells (right-aligned).
pub(crate) fn pad_left(s: &str, w: usize) -> String {
    let n = width(s);
    let mut out: String = std::iter::repeat_n(' ', w.saturating_sub(n)).collect();
    out.push_str(s);
    out
}

/// Lines of `s` with trailing spaces removed, joined by `\n`.
pub(crate) fn trim_lines(s: &str) -> String {
    s.lines().map(str::trim_end).collect::<Vec<_>>().join("\n")
}

/// A path argument as typed (quotes removed by [`args`]).
pub(crate) fn path(arg: &str) -> std::path::PathBuf {
    std::path::PathBuf::from(arg)
}
