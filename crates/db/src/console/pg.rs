//! psql: reading input (`;` outside quotes and parentheses, backslash
//! commands, `:var` substitution) and its meta-commands.

use std::collections::BTreeMap;
use std::time::Duration;

use super::data::{DataFormat, DataKind, Header};
use super::format::{Expanded, LineStyle, PgFormat};
use super::scan::{self, End, Open, Scan, Unit};
use super::{Console, FileOp, ListKind, Meta, Step, refuse_connect, refuse_pipe, refuse_program, truthy};

// ---------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum St {
    Normal,
    Single { escapes: bool },
    Double,
    Block(u32),
    Dollar,
}

/// Splits `input` the way psql's lexer does; `vars` are substituted for
/// `:name`, `:'name'` (as a literal) and `:"name"` (as an identifier).
pub(crate) fn scan(input: &str, vars: &BTreeMap<String, String>) -> Scan {
    let chars: Vec<char> = input.chars().collect();
    let mut out = Scan::default();
    let mut buf = String::new();
    let mut st = St::Normal;
    let mut tag = String::new();
    let mut paren: u32 = 0;
    // A `:var` went into the statement being read.
    let mut substituted = false;
    let mut i = 0;
    let at = |i: usize, s: &str| -> bool {
        let mut j = i;
        for c in s.chars() {
            if chars.get(j) != Some(&c) {
                return false;
            }
            j += 1;
        }
        true
    };
    while i < chars.len() {
        let c = chars[i];
        match st {
            St::Normal => match c {
                '-' if chars.get(i + 1) == Some(&'-') => {
                    let end = chars[i..].iter().position(|&c| c == '\n').map_or(chars.len(), |p| i + p);
                    // A comment before any statement text is dropped.
                    if !buf.trim().is_empty() {
                        buf.extend(&chars[i..end]);
                    }
                    i = end;
                    continue;
                }
                '/' if chars.get(i + 1) == Some(&'*') => {
                    st = St::Block(1);
                    buf.push_str("/*");
                    i += 2;
                    continue;
                }
                '\'' => {
                    let escapes = i > 0
                        && matches!(chars[i - 1], 'E' | 'e')
                        && (i < 2 || !(chars[i - 2].is_alphanumeric() || chars[i - 2] == '_'));
                    st = St::Single { escapes };
                    buf.push(c);
                }
                '"' => {
                    st = St::Double;
                    buf.push(c);
                }
                '$' if i == 0 || !(chars[i - 1].is_alphanumeric() || chars[i - 1] == '_') => {
                    // `$tag$` or `$$`.
                    let mut j = i + 1;
                    while j < chars.len() && (chars[j].is_alphanumeric() || chars[j] == '_') {
                        j += 1;
                    }
                    if chars.get(j) == Some(&'$') && !chars.get(i + 1).is_some_and(|c| c.is_ascii_digit()) {
                        tag = chars[i..=j].iter().collect();
                        buf.push_str(&tag);
                        st = St::Dollar;
                        i = j + 1;
                        continue;
                    }
                    buf.push(c);
                }
                '(' => {
                    paren += 1;
                    buf.push(c);
                }
                ')' => {
                    paren = paren.saturating_sub(1);
                    buf.push(c);
                }
                // Not inside a `BEGIN ATOMIC` body, by the query tab's rules.
                ';' if paren == 0 && !crate::sql::semicolon_inside(&buf, &crate::sql::LexRules::STANDARD) => {
                    let text = buf.trim().to_string();
                    if !text.is_empty() {
                        if std::mem::take(&mut substituted) {
                            out.substituted.push(text.clone());
                        }
                        out.units.push(Unit::Sql { text, end: End::Semicolon });
                    }
                    buf.clear();
                }
                '\\' => {
                    if chars.get(i + 1) == Some(&'\\') {
                        // `\\` separates meta-commands on one line.
                        i += 2;
                        continue;
                    }
                    let end = chars[i..].iter().position(|&c| c == '\n').map_or(chars.len(), |p| i + p);
                    let line: String = chars[i..end].iter().collect();
                    let text = substitute(line.trim_end(), vars);
                    let before = std::mem::take(&mut buf).trim().to_string();
                    if std::mem::take(&mut substituted) && !before.is_empty() {
                        out.substituted.push(before.clone());
                    }
                    paren = 0;
                    out.units.push(Unit::Command { text, before });
                    i = end + 1;
                    continue;
                }
                ':' if chars.get(i + 1) == Some(&':') => {
                    buf.push_str("::");
                    i += 2;
                    continue;
                }
                ':' => {
                    if let Some((value, len)) = variable(&chars[i..], vars) {
                        buf.push_str(&value);
                        substituted = true;
                        i += len;
                        continue;
                    }
                    buf.push(c);
                }
                _ => buf.push(c),
            },
            St::Single { escapes } => {
                buf.push(c);
                if escapes && c == '\\' {
                    if let Some(&n) = chars.get(i + 1) {
                        buf.push(n);
                        i += 2;
                        continue;
                    }
                } else if c == '\'' {
                    if chars.get(i + 1) == Some(&'\'') {
                        buf.push('\'');
                        i += 2;
                        continue;
                    }
                    st = St::Normal;
                }
            }
            St::Double => {
                buf.push(c);
                if c == '"' {
                    if chars.get(i + 1) == Some(&'"') {
                        buf.push('"');
                        i += 2;
                        continue;
                    }
                    st = St::Normal;
                }
            }
            St::Block(depth) => {
                if at(i, "*/") {
                    buf.push_str("*/");
                    st = if depth == 1 { St::Normal } else { St::Block(depth - 1) };
                    i += 2;
                    continue;
                }
                if at(i, "/*") {
                    buf.push_str("/*");
                    st = St::Block(depth + 1);
                    i += 2;
                    continue;
                }
                buf.push(c);
            }
            St::Dollar => {
                if at(i, &tag) {
                    buf.push_str(&tag);
                    i += tag.chars().count();
                    st = St::Normal;
                    continue;
                }
                buf.push(c);
            }
        }
        i += 1;
    }
    out.open = match st {
        St::Normal if paren > 0 => Open::Paren,
        St::Normal => Open::None,
        St::Single { .. } => Open::Single,
        St::Double => Open::Double,
        St::Block(_) => Open::Comment,
        St::Dollar => Open::Dollar,
    };
    if substituted && !buf.trim().is_empty() {
        out.substituted.push(buf.trim().to_string());
    }
    out.rest = buf;
    out
}

/// `:name`, `:'name'`, `:"name"` at the start of `s`, when `name` is set:
/// its substitution and the characters it takes.
fn variable(s: &[char], vars: &BTreeMap<String, String>) -> Option<(String, usize)> {
    let quote = match s.get(1) {
        Some('\'') => Some('\''),
        Some('"') => Some('"'),
        _ => None,
    };
    let start = if quote.is_some() { 2 } else { 1 };
    let mut j = start;
    while j < s.len() && (s[j].is_alphanumeric() || s[j] == '_') {
        j += 1;
    }
    if j == start {
        return None;
    }
    let name: String = s[start..j].iter().collect();
    let value = vars.get(&name)?;
    match quote {
        None => Some((value.clone(), j)),
        Some(q) => {
            if s.get(j) != Some(&q) {
                return None;
            }
            let v = if q == '\'' { crate::sql::quote_literal_standard(value) } else { crate::sql::quote_ident_standard(value) };
            Some((v, j + 1))
        }
    }
}

/// Variables in a meta-command's arguments (outside quotes).
fn substitute(line: &str, vars: &BTreeMap<String, String>) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let mut quote: Option<char> = None;
    while i < chars.len() {
        let c = chars[i];
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                }
                out.push(c);
            }
            None if c == '\'' => {
                quote = Some(c);
                out.push(c);
            }
            None if c == ':' => {
                if let Some((v, n)) = variable(&chars[i..], vars) {
                    out.push_str(&v);
                    i += n;
                    continue;
                }
                out.push(c);
            }
            None => out.push(c),
        }
        i += 1;
    }
    out
}

// ---------------------------------------------------------------------------
// Steps
// ---------------------------------------------------------------------------

pub(crate) fn parse(c: &mut Console, input: &str, script: bool) -> Vec<Step> {
    let s = scan(input, &c.vars);
    let mut steps = Vec::new();
    for u in s.units {
        match u {
            Unit::Sql { text, .. } => steps.push(sql(c, text, false, None)),
            Unit::Command { text, before } => command(c, &text, before, &mut steps),
            Unit::Kept(text) => steps.push(Step::Input(text)),
        }
    }
    let rest = s.rest.trim();
    if !rest.is_empty() {
        steps.push(if !script {
            Step::Input(rest.to_string())
        } else if crate::sql::semicolon_inside(rest, &crate::sql::LexRules::STANDARD) {
            Step::Error(super::UNCLOSED.into())
        } else {
            sql(c, rest.to_string(), false, None)
        });
    }
    // A statement with `:var`s in it: its result says what ran.
    for st in &steps {
        if let Step::Sql { text, .. } | Step::Watch { text, .. } = st
            && s.substituted.contains(text)
        {
            c.note_ran_as(text, text);
        }
    }
    steps
}

fn sql(_c: &Console, text: String, expanded: bool, output: Option<std::path::PathBuf>) -> Step {
    let up = scan::squash_upper(&text);
    if up.starts_with("COPY ") && (up.contains(" FROM STDIN") || up.contains(" TO STDOUT")) {
        return Step::Refused {
            command: "COPY".into(),
            why: "COPY … FROM STDIN and TO STDOUT need psql's copy protocol, which this terminal doesn't use.".into(),
            instead: "Use \\copy instead: \\copy t from 'data.csv' csv header".into(),
        };
    }
    Step::Sql { text, expanded, output }
}

/// One backslash command; `before`: the query buffer typed ahead of it.
fn command(c: &mut Console, line: &str, before: String, steps: &mut Vec<Step>) {
    let body = &line[1..];
    // The name: letters and digits (with `+`), or one other character.
    let name_len = if body.starts_with(|ch: char| ch.is_ascii_alphabetic()) {
        body.find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_' || ch == '+')).unwrap_or(body.len())
    } else {
        body.chars().next().map_or(0, char::len_utf8)
    };
    let name = &body[..name_len];
    let rest = body[name_len..].trim();
    let shown = format!("\\{name}");
    let buffer_or_last = |c: &Console| if before.is_empty() { c.last.clone().unwrap_or_default() } else { before.clone() };
    let mut keep_buffer = true;
    match name {
        "g" | "gx" => {
            keep_buffer = false;
            let text = buffer_or_last(c);
            if rest.starts_with('|') {
                steps.push(refuse_pipe("\\g", "\\g out.txt"));
            } else if text.is_empty() {
                steps.push(Step::Error("\\g: the query buffer is empty".into()));
            } else {
                let output = scan::args(rest).into_iter().next().map(|a| scan::path(&a.text));
                steps.push(sql(c, text, name == "gx", output));
            }
        }
        "watch" => {
            keep_buffer = false;
            let text = buffer_or_last(c);
            let mut every = Duration::from_secs(2);
            for a in scan::args(rest) {
                let v = a.text.strip_prefix("i=").or_else(|| a.text.strip_prefix("interval=")).unwrap_or(&a.text);
                if let Ok(secs) = v.parse::<f64>()
                    && secs > 0.0
                {
                    every = Duration::from_secs_f64(secs.max(0.1));
                }
            }
            if text.is_empty() {
                steps.push(Step::Error("\\watch cannot be used with an empty query".into()));
            } else {
                steps.push(Step::Watch { text, every, expanded: false });
            }
        }
        "x" => {
            let v = match rest.to_ascii_lowercase().as_str() {
                "" => Some(if c.settings.expanded == Expanded::Off { Expanded::On } else { Expanded::Off }),
                "auto" => Some(Expanded::Auto),
                v if truthy(v) => Some(Expanded::On),
                "off" | "false" | "0" | "no" | "f" | "n" => Some(Expanded::Off),
                _ => None,
            };
            match v {
                Some(v) => {
                    c.settings.expanded = v;
                    steps.push(Step::Output(expanded_text(v).into()));
                }
                None => steps.push(Step::Error(format!("\\x: unrecognized value \"{rest}\" for \"expanded\""))),
            }
        }
        "timing" => {
            let on = if rest.is_empty() { !c.settings.timing } else { truthy(rest) };
            c.settings.timing = on;
            steps.push(Step::Output(format!("Timing is {}.", if on { "on" } else { "off" })));
        }
        "pset" => pset(c, rest, steps),
        "d" | "d+" | "dt" | "dt+" | "dv" | "dv+" | "df" | "df+" | "dn" | "dn+" | "du" | "du+" | "l" | "l+" | "list" | "list+" => {
            let verbose = name.ends_with('+');
            let base = name.trim_end_matches('+');
            let pattern = scan::args(rest).into_iter().next().map(|a| if a.quoted { format!("\"{}\"", a.text) } else { a.text });
            let kind = match base {
                "d" => {
                    match pattern {
                        Some(p) => steps.push(Step::Meta(Meta::Describe { name: p, verbose })),
                        None => steps.push(Step::Meta(Meta::List { kind: ListKind::Relations, pattern: None, verbose })),
                    }
                    None
                }
                "dt" => Some(ListKind::Tables),
                "dv" => Some(ListKind::Views),
                "df" => Some(ListKind::Functions),
                "dn" => Some(ListKind::Schemas),
                "du" => Some(ListKind::Roles),
                _ => Some(ListKind::Databases),
            };
            if let Some(kind) = kind {
                steps.push(Step::Meta(Meta::List { kind, pattern: scan::args(rest).into_iter().next().map(|a| a.text), verbose }));
            }
        }
        "i" | "include" | "ir" | "include_relative" => match scan::args(rest).into_iter().next() {
            Some(a) => steps.push(Step::File(FileOp::Execute { path: scan::path(&a.text), relative: name.starts_with("ir") || name == "include_relative" })),
            None => steps.push(Step::Error(format!("\\{name}: missing required argument"))),
        },
        "set" => {
            let a = scan::args(rest);
            match a.split_first() {
                None => {
                    let list: Vec<String> = c.vars.iter().map(|(k, v)| format!("{k} = '{v}'")).collect();
                    steps.push(Step::Output(list.join("\n")));
                }
                // The terminal draws its own prompt: PROMPT1/2/3 are not kept.
                Some((n, _)) if matches!(n.text.as_str(), "PROMPT1" | "PROMPT2" | "PROMPT3") => {
                    steps.push(Step::Unsupported { command: format!("\\set {}", n.text) });
                }
                // Every write waits for COMMIT, which is what AUTOCOMMIT off
                // asks for; on is refused, never silently ignored.
                Some((n, values)) if n.text == "AUTOCOMMIT" => {
                    if super::truthy(&values.iter().map(|a| a.text.as_str()).collect::<String>()) {
                        steps.push(Step::Unsupported { command: "\\set AUTOCOMMIT on".into() });
                    }
                }
                Some((n, values)) => {
                    let v: String = values.iter().map(|a| a.text.as_str()).collect();
                    c.vars.insert(n.text.clone(), v);
                }
            }
        }
        "unset" => match scan::args(rest).into_iter().next() {
            Some(n) => {
                c.vars.remove(&n.text);
            }
            None => steps.push(Step::Error("\\unset: missing required argument".into())),
        },
        "echo" => {
            let a = scan::args(rest);
            let (newline, a) = match a.first() {
                Some(f) if f.text == "-n" && !f.quoted => (false, &a[1..]),
                _ => (true, &a[..]),
            };
            let _ = newline;
            steps.push(Step::Output(a.iter().map(|a| a.text.as_str()).collect::<Vec<_>>().join(" ")));
        }
        "?" => steps.push(Step::Output(HELP.trim_end().into())),
        "h" | "help" => steps.push(Step::Output(sql_help(rest))),
        "o" | "out" => {
            if rest.starts_with('|') {
                steps.push(refuse_pipe("\\o", "\\o out.txt"));
            } else {
                let path = scan::args(rest).into_iter().next().map(|a| scan::path(&a.text));
                steps.push(Step::File(FileOp::WriteOutput { path, append: false }));
            }
        }
        "w" | "write" => {
            if rest.starts_with('|') {
                steps.push(refuse_pipe("\\w", "\\w query.sql"));
            } else {
                match scan::args(rest).into_iter().next() {
                    Some(a) => steps.push(Step::File(FileOp::WriteStatement { path: scan::path(&a.text), text: buffer_or_last(c), append: false })),
                    None => steps.push(Step::Error("\\w: missing required argument".into())),
                }
            }
        }
        "e" | "edit" => {
            keep_buffer = false;
            match scan::args(rest).into_iter().next() {
                Some(a) => steps.push(Step::File(FileOp::LoadStatement { path: scan::path(&a.text) })),
                None => steps.push(Step::Edit { text: buffer_or_last(c) }),
            }
        }
        "copy" => steps.push(copy(rest)),
        "q" | "quit" => {
            keep_buffer = false;
            steps.push(Step::Quit);
        }
        "!" => steps.push(refuse_program("\\!")),
        "c" | "connect" => steps.push(refuse_connect(&shown)),
        _ => steps.push(Step::Unsupported { command: shown }),
    }
    if keep_buffer && !before.is_empty() {
        steps.push(Step::Input(before));
    }
}

fn expanded_text(v: Expanded) -> &'static str {
    match v {
        Expanded::On => "Expanded display is on.",
        Expanded::Off => "Expanded display is off.",
        Expanded::Auto => "Expanded display is used automatically.",
    }
}

fn pset(c: &mut Console, rest: &str, steps: &mut Vec<Step>) {
    let a = scan::args(rest);
    let s = &mut c.settings;
    let Some(opt) = a.first() else {
        let list = [
            format!("border                   {}", s.border),
            format!("expanded                 {}", match s.expanded { Expanded::On => "on", Expanded::Off => "off", Expanded::Auto => "auto" }),
            format!("fieldsep                 '{}'", s.fieldsep),
            format!("footer                   {}", if s.footer { "on" } else { "off" }),
            format!("format                   {}", pg_format_name(s.format)),
            format!("linestyle                {}", if s.linestyle == LineStyle::Unicode { "unicode" } else { "ascii" }),
            format!("null                     '{}'", s.null),
            "pager                    0".to_string(),
            format!("title                    {}", s.title.as_deref().unwrap_or("")),
            format!("tuples_only              {}", if s.tuples_only { "on" } else { "off" }),
        ];
        steps.push(Step::Output(list.join("\n").trim_end().to_string()));
        return;
    };
    let value = a.get(1).map(|v| v.text.as_str());
    let toggle = |cur: bool| value.map_or(!cur, truthy);
    let msg = match opt.text.as_str() {
        "border" => match value.and_then(|v| v.parse::<u8>().ok()) {
            Some(b) => {
                s.border = b.min(2);
                format!("Border style is {}.", s.border)
            }
            None => format!("Border style is {}.", s.border),
        },
        "null" => {
            if let Some(v) = value {
                s.null = v.to_string();
            }
            format!("Null display is \"{}\".", s.null)
        }
        "format" => {
            match value.map(str::to_ascii_lowercase).as_deref() {
                Some("aligned") => s.format = PgFormat::Aligned,
                Some("unaligned") => s.format = PgFormat::Unaligned,
                Some("csv") => s.format = PgFormat::Csv,
                None => {}
                Some(other) => {
                    steps.push(Step::Error(format!("\\pset: allowed formats are aligned, csv, unaligned (not {other})")));
                    return;
                }
            }
            format!("Output format is {}.", pg_format_name(s.format))
        }
        "footer" => {
            s.footer = toggle(s.footer);
            format!("Default footer is {}.", if s.footer { "on" } else { "off" })
        }
        "tuples_only" => {
            s.tuples_only = toggle(s.tuples_only);
            format!("Tuples only is {}.", if s.tuples_only { "on" } else { "off" })
        }
        "title" => {
            s.title = value.map(str::to_string).filter(|v| !v.is_empty());
            match &s.title {
                Some(t) => format!("Title is \"{t}\"."),
                None => "Title is unset.".into(),
            }
        }
        "fieldsep" => {
            if let Some(v) = value {
                s.fieldsep = v.to_string();
            }
            format!("Field separator is \"{}\".", s.fieldsep)
        }
        "expanded" | "x" => {
            s.expanded = match value.map(str::to_ascii_lowercase).as_deref() {
                None => if s.expanded == Expanded::Off { Expanded::On } else { Expanded::Off },
                Some("auto") => Expanded::Auto,
                Some(v) if truthy(v) => Expanded::On,
                Some(_) => Expanded::Off,
            };
            expanded_text(s.expanded).to_string()
        }
        "linestyle" => {
            match value.map(str::to_ascii_lowercase).as_deref() {
                Some("ascii") => s.linestyle = LineStyle::Ascii,
                Some("unicode") => s.linestyle = LineStyle::Unicode,
                None => {}
                Some(_) => {
                    steps.push(Step::Error("\\pset: allowed line styles are ascii, old-ascii, unicode".into()));
                    return;
                }
            }
            format!("Line style is {}.", if s.linestyle == LineStyle::Unicode { "unicode" } else { "ascii" })
        }
        // Jnana pages long results inside their block.
        "pager" => "Pager usage is off.".to_string(),
        other => {
            steps.push(Step::Error(format!("\\pset: unknown option: {other}")));
            return;
        }
    };
    steps.push(Step::Output(msg));
}

fn pg_format_name(f: PgFormat) -> &'static str {
    match f {
        PgFormat::Aligned => "aligned",
        PgFormat::Unaligned => "unaligned",
        PgFormat::Csv => "csv",
    }
}

/// `\copy {table [(cols)] | (query)} {from | to} {'file' | stdout | stdin | program 'cmd'} [options]`.
fn copy(rest: &str) -> Step {
    let usage = || Step::Error("\\copy: parse error at end of line".into());
    let rest = rest.trim();
    // The source: a parenthesized query, or a table with optional columns.
    let (source, after) = if rest.starts_with('(') {
        match matching_paren(rest) {
            Some(end) => (rest[..=end].to_string(), rest[end + 1..].trim()),
            None => return usage(),
        }
    } else {
        let (t, mut after) = scan::first_word(rest);
        let mut source = t.to_string();
        if after.starts_with('(')
            && let Some(end) = matching_paren(after)
        {
            source.push(' ');
            source.push_str(&after[..=end]);
            after = after[end + 1..].trim();
        }
        (source, after)
    };
    let a = scan::args(after);
    let Some(dir) = a.first().map(|d| d.text.to_ascii_lowercase()) else { return usage() };
    let Some(target) = a.get(1) else { return usage() };
    let target_word = target.text.to_ascii_lowercase();
    if !target.quoted && target_word == "program" {
        return Step::Refused {
            command: "\\copy … program".into(),
            why: "\\copy … program runs a program, and this terminal never starts programs.".into(),
            instead: "Copy to or from a file instead: \\copy … to 'out.csv' csv header".into(),
        };
    }
    let opts = &a[2..];
    let format = copy_format(opts);
    let path = match (target.quoted, target_word.as_str()) {
        (false, "stdin" | "pstdin") => return Step::Unsupported { command: "\\copy … from stdin".into() },
        (false, "stdout" | "pstdout") => None,
        _ => Some(scan::path(&target.text)),
    };
    match dir.as_str() {
        "from" => {
            let Some(path) = path else { return usage() };
            if source.starts_with('(') {
                return Step::Error("\\copy: a query can only be copied to a file".into());
            }
            let (table, columns) = table_columns(&source);
            Step::File(FileOp::ReadData { path, table, columns, format })
        }
        "to" => {
            let query = if source.starts_with('(') {
                source[1..source.len() - 1].trim().to_string()
            } else {
                let (table, columns) = table_columns(&source);
                let cols = if columns.is_empty() { "*".to_string() } else { columns.join(", ") };
                format!("SELECT {cols} FROM {table}")
            };
            Step::File(FileOp::WriteData { query, path, format })
        }
        _ => usage(),
    }
}

/// The index of the `)` closing the `(` at the start of `s`, outside quotes.
pub(crate) fn matching_paren(s: &str) -> Option<usize> {
    let mut depth = 0u32;
    let mut quote: Option<char> = None;
    for (i, c) in s.char_indices() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None => match c {
                '\'' | '"' => quote = Some(c),
                '(' => depth += 1,
                ')' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return Some(i);
                    }
                }
                _ => {}
            },
        }
    }
    None
}

/// `orders (id, total)` → ("orders", ["id", "total"]).
pub(crate) fn table_columns(source: &str) -> (String, Vec<String>) {
    match source.find('(') {
        Some(p) => {
            let cols = source[p + 1..].trim_end().trim_end_matches(')');
            (source[..p].trim().to_string(), cols.split(',').map(|c| c.trim().to_string()).filter(|c| !c.is_empty()).collect())
        }
        None => (source.trim().to_string(), Vec::new()),
    }
}

/// The options after the file: `csv`, `header`, `delimiter ','`, `null 'x'`,
/// `quote '"'`, `escape '\'`, in the old form or `with (format csv, …)`.
fn copy_format(opts: &[scan::Arg]) -> DataFormat {
    let mut words: Vec<String> = Vec::new();
    for o in opts {
        if o.quoted {
            words.push(format!("'{}", o.text));
        } else {
            for w in o.text.split([',', '(', ')']) {
                if !w.is_empty() {
                    words.push(w.to_ascii_lowercase());
                }
            }
        }
    }
    let mut f = DataFormat::text();
    let mut header = false;
    let mut i = 0;
    let value = |i: usize| -> Option<String> {
        let w = words.get(i)?;
        let w = if w == "as" { words.get(i + 1)? } else { w };
        Some(w.strip_prefix('\'').unwrap_or(w).to_string())
    };
    while i < words.len() {
        match words[i].as_str() {
            "csv" => f = DataFormat { header: f.header, ..DataFormat::csv() },
            "format" => {
                if value(i + 1).as_deref() == Some("csv") {
                    f = DataFormat { header: f.header, ..DataFormat::csv() };
                }
                i += 1;
            }
            "header" => {
                header = !matches!(words.get(i + 1).map(String::as_str), Some("false" | "off" | "0"));
                if matches!(words.get(i + 1).map(String::as_str), Some("true" | "on" | "1" | "false" | "off" | "0")) {
                    i += 1;
                }
            }
            "delimiter" => {
                if let Some(v) = value(i + 1) {
                    f.delimiter = v.chars().next().unwrap_or(f.delimiter);
                }
                i += if words.get(i + 1).map(String::as_str) == Some("as") { 2 } else { 1 };
            }
            "null" => {
                if let Some(v) = value(i + 1) {
                    f.null = v;
                }
                i += if words.get(i + 1).map(String::as_str) == Some("as") { 2 } else { 1 };
            }
            "quote" => {
                if let Some(v) = value(i + 1) {
                    f.quote = v.chars().next();
                }
                i += if words.get(i + 1).map(String::as_str) == Some("as") { 2 } else { 1 };
            }
            "escape" => {
                if let Some(v) = value(i + 1) {
                    f.escape = v.chars().next();
                }
                i += if words.get(i + 1).map(String::as_str) == Some("as") { 2 } else { 1 };
            }
            _ => {}
        }
        i += 1;
    }
    if header {
        f.header = Header::Skip;
    }
    if f.kind == DataKind::Csv && f.escape == Some('\\') && f.quote == Some('"') {
        f.escape = None;
    }
    f
}

const HELP: &str = r#"General
  \q                     close this terminal tab

Help
  \?                     show this list of commands
  \h [NAME]              help on SQL commands

Query Buffer
  \e [FILE]              edit the query in the scratch tab, or load FILE into the prompt
  \g [FILE]              run the query (or the last one); send its result to FILE
  \gx [FILE]             as \g, with expanded output
  \w FILE                write the query to FILE
  \watch [SEC]           run the query every SEC seconds, until cancelled

Input/Output
  \copy ...              copy data between a file and a table (or query)
  \echo [-n] [STRING]    write STRING to the output
  \i FILE                run commands from FILE
  \ir FILE               as \i, relative to the folder of the file being run
  \o [FILE]              send all query results to FILE (\o alone: back here)

Informational (options: + = more detail)
  \d[+] [NAME]           describe table, view or sequence; list them without NAME
  \df[+] [PATTERN]       list functions
  \dn[+] [PATTERN]       list schemas
  \dt[+] [PATTERN]       list tables
  \du[+] [PATTERN]       list roles
  \dv[+] [PATTERN]       list views
  \l[+]  [PATTERN]       list databases

Formatting
  \pset [NAME [VALUE]]   set an output option (border, format, footer, null,
                         title, tuples_only, fieldsep, expanded)
  \x [on|off|auto]       expanded output
  \timing [on|off]       show how long each statement takes

Variables
  \set [NAME [VALUE]]    set a variable; list them without NAME

Jnana's terminal runs SQL only: \! and piped output (\o |, \g |) are refused.
"#;

const SQL_COMMANDS: &[(&str, &str, &str)] = &[
    ("SELECT", "retrieve rows from a table or view", "SELECT [ ALL | DISTINCT [ ON ( expression [, ...] ) ] ]\n    [ * | expression [ [ AS ] output_name ] [, ...] ]\n    [ FROM from_item [, ...] ]\n    [ WHERE condition ]\n    [ GROUP BY grouping_element [, ...] ]\n    [ HAVING condition ]\n    [ ORDER BY expression [ ASC | DESC ] [, ...] ]\n    [ LIMIT { count | ALL } ]\n    [ OFFSET start ]"),
    ("INSERT", "create new rows in a table", "INSERT INTO table_name [ AS alias ] [ ( column_name [, ...] ) ]\n    { DEFAULT VALUES | VALUES ( { expression | DEFAULT } [, ...] ) [, ...] | query }\n    [ ON CONFLICT [ conflict_target ] conflict_action ]\n    [ RETURNING * | output_expression [ [ AS ] output_name ] [, ...] ]"),
    ("UPDATE", "update rows of a table", "UPDATE [ ONLY ] table_name [ * ] [ [ AS ] alias ]\n    SET { column_name = { expression | DEFAULT } } [, ...]\n    [ FROM from_item [, ...] ]\n    [ WHERE condition ]\n    [ RETURNING * | output_expression [ [ AS ] output_name ] [, ...] ]"),
    ("DELETE", "delete rows of a table", "DELETE FROM [ ONLY ] table_name [ * ] [ [ AS ] alias ]\n    [ USING from_item [, ...] ]\n    [ WHERE condition ]\n    [ RETURNING * | output_expression [ [ AS ] output_name ] [, ...] ]"),
    ("BEGIN", "start a transaction block", "BEGIN [ WORK | TRANSACTION ] [ transaction_mode [, ...] ]"),
    ("COMMIT", "commit the current transaction", "COMMIT [ WORK | TRANSACTION ] [ AND [ NO ] CHAIN ]"),
    ("ROLLBACK", "abort the current transaction", "ROLLBACK [ WORK | TRANSACTION ] [ AND [ NO ] CHAIN ]"),
    ("CREATE TABLE", "define a new table", "CREATE [ TEMPORARY ] TABLE [ IF NOT EXISTS ] table_name ( [\n  { column_name data_type [ COLLATE collation ] [ column_constraint [ ... ] ]\n    | table_constraint }\n    [, ... ]\n] )"),
    ("CREATE INDEX", "define a new index", "CREATE [ UNIQUE ] INDEX [ CONCURRENTLY ] [ [ IF NOT EXISTS ] name ] ON [ ONLY ] table_name [ USING method ]\n    ( { column_name | ( expression ) } [ ASC | DESC ] [, ...] )\n    [ WHERE predicate ]"),
    ("EXPLAIN", "show the execution plan of a statement", "EXPLAIN [ ( option [, ...] ) ] statement\nEXPLAIN [ ANALYZE ] [ VERBOSE ] statement"),
    ("SET", "change a run-time parameter", "SET [ SESSION | LOCAL ] configuration_parameter { TO | = } { value | 'value' | DEFAULT }"),
];

fn sql_help(topic: &str) -> String {
    let topic = scan::squash_upper(topic);
    if topic.is_empty() {
        let mut out = String::from("Available help:\n");
        for (name, _, _) in SQL_COMMANDS {
            out.push_str("  ");
            out.push_str(name);
            out.push('\n');
        }
        out.push_str("\nThe full reference: https://www.postgresql.org/docs/current/sql-commands.html");
        return out;
    }
    match SQL_COMMANDS.iter().find(|(n, _, _)| *n == topic) {
        Some((name, what, syntax)) => {
            let page = name.to_ascii_lowercase().replace(' ', "");
            format!("Command:     {name}\nDescription: {what}\nSyntax:\n{syntax}\n\nURL: https://www.postgresql.org/docs/current/sql-{page}.html")
        }
        None => format!("No help available for \"{}\".\nTry \\h with no arguments to see available help.", topic.to_ascii_lowercase()),
    }
}
