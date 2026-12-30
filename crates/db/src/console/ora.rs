//! SQL*Plus / SQLcl: the SQL buffer (`;` at the end of a line, `/` on its
//! own line, PL/SQL blocks that only `/` ends), SQL*Plus commands with their
//! abbreviations, `&` substitution, and bind variables.

use super::data::{DataFormat, Header};
use super::format::{ColumnFormat, SqlFormat};
use super::scan::{self, End, Open, Scan, Unit};
use super::{BindVar, Console, EndTxn, FileOp, Meta, OnError, Step, refuse_connect, refuse_program};

/// DBMS_OUTPUT lines that carry a bind variable's value back:
/// `MARK name VALUE value` or `MARK name NULL`.
pub(crate) const BIND_MARK: &str = "\u{1}";
pub(crate) const BIND_VALUE: &str = "\u{2}";
pub(crate) const BIND_NULL: &str = "\u{3}";

/// SQL*Plus and SQLcl commands: full name, shortest abbreviation.
const COMMANDS: &[(&str, usize)] = &[
    ("ACCEPT", 3), ("ALIAS", 5), ("APEX", 4), ("APPEND", 1), ("ARCHIVE", 7), ("ATTRIBUTE", 4), ("BREAK", 3),
    ("BRIDGE", 6), ("BTITLE", 3), ("CD", 2), ("CHANGE", 1), ("CLEAR", 2), ("COLUMN", 3), ("COMPUTE", 4),
    ("CONNECT", 4), ("COPY", 4), ("CTAS", 4), ("DDL", 3), ("DEFINE", 3), ("DEL", 3), ("DESCRIBE", 4),
    ("DISCONNECT", 4), ("EDIT", 2), ("EXECUTE", 4), ("EXIT", 4), ("FORMAT", 6), ("GET", 3), ("HELP", 4),
    ("HISTORY", 4), ("HOST", 2), ("INFO", 4), ("INPUT", 1), ("LIST", 1), ("LOAD", 4), ("NET", 3), ("OERR", 4),
    ("PASSWORD", 5), ("PAUSE", 3), ("PRINT", 3), ("PROMPT", 3), ("QUIT", 4), ("RECOVER", 7), ("REMARK", 3),
    ("REPEAT", 6), ("REPFOOTER", 4), ("REPHEADER", 4), ("RUN", 1), ("SAVE", 3), ("SCRIPT", 6), ("SET", 3),
    ("SHOW", 3), ("SHUTDOWN", 8), ("SODA", 4), ("SPOOL", 3), ("SSHTUNNEL", 9), ("START", 3), ("STARTUP", 7),
    ("STORE", 5), ("TIMING", 4), ("TNSPING", 7), ("TTITLE", 3), ("UNDEFINE", 5), ("UNLOAD", 6),
    ("VARIABLE", 3), ("WHENEVER", 8), ("XQUERY", 6),
];

/// The command `word` abbreviates, if any.
fn canonical(word: &str, table: &[(&'static str, usize)]) -> Option<&'static str> {
    let w = word.to_ascii_uppercase();
    table.iter().find(|(full, min)| w.len() >= *min && full.starts_with(w.as_str())).map(|(f, _)| *f)
}

/// Whether line `t` (trimmed, first of a statement) is a SQL*Plus command.
fn is_command(t: &str) -> bool {
    if t.starts_with('@') || t.starts_with('!') || t.starts_with('$') {
        return true;
    }
    let (word, rest) = scan::first_word(t);
    let word = word.trim_end_matches(';');
    match canonical(word, COMMANDS) {
        Some("SET") => {
            let next = scan::first_word(rest).0.to_ascii_uppercase();
            !matches!(next.as_str(), "TRANSACTION" | "ROLE" | "CONSTRAINT" | "CONSTRAINTS")
        }
        Some(_) => true,
        None => false,
    }
}

/// The SQL*Plus / SQLcl command `statement` begins with (`SET`, `EXECUTE`,
/// `HOST` …; `@` for a script), if it does: by the first line after its
/// comments, as the terminal reads it. Such a command is not SQL, so a query
/// tab says so instead of sending it to the server.
pub fn sqlplus_command(statement: &str) -> Option<&'static str> {
    let line = skip_leading_comments(statement).lines().next()?.trim();
    if !is_command(line) {
        return None;
    }
    if line.starts_with('@') {
        return Some("@");
    }
    if line.starts_with(['!', '$']) {
        return Some("HOST");
    }
    canonical(scan::first_word(line).0.trim_end_matches(';'), COMMANDS)
}

/// The number of lines in the buffer being typed.
pub(crate) fn buffer_lines(input: &str) -> usize {
    input.split('\n').count()
}

#[derive(Clone, Copy, PartialEq)]
enum St {
    Normal,
    Single,
    QQuote(char),
    Double,
    Block,
}

/// Reads one line from state `st`: the state after it, the byte index of
/// its last character of code (outside strings and comments), and the byte
/// indexes of its `;` in code, in order.
fn lex_line(line: &str, mut st: St) -> (St, Option<usize>, Vec<usize>) {
    let mut last = None;
    let mut semis = Vec::new();
    let b: Vec<(usize, char)> = line.char_indices().collect();
    let mut k = 0;
    while k < b.len() {
        let (i, c) = b[k];
        let next = b.get(k + 1).map(|x| x.1);
        match st {
            St::Normal => match c {
                '-' if next == Some('-') => break,
                '/' if next == Some('*') => {
                    st = St::Block;
                    k += 2;
                    continue;
                }
                '\'' => {
                    let q = k >= 1 && matches!(b[k - 1].1, 'q' | 'Q') && (k < 2 || !(b[k - 2].1.is_alphanumeric() || b[k - 2].1 == '_'));
                    st = match (q, next) {
                        (true, Some(open)) => {
                            k += 1;
                            St::QQuote(match open {
                                '[' => ']',
                                '{' => '}',
                                '(' => ')',
                                '<' => '>',
                                other => other,
                            })
                        }
                        _ => St::Single,
                    };
                    last = Some(i);
                }
                '"' => {
                    st = St::Double;
                    last = Some(i);
                }
                ';' => {
                    semis.push(i);
                    last = Some(i);
                }
                c if !c.is_whitespace() => last = Some(i),
                _ => {}
            },
            St::Single => {
                if c == '\'' {
                    if next == Some('\'') {
                        k += 2;
                        continue;
                    }
                    st = St::Normal;
                    last = Some(i);
                }
            }
            St::QQuote(close) => {
                if c == close && next == Some('\'') {
                    st = St::Normal;
                    last = Some(b[k + 1].0);
                    k += 2;
                    continue;
                }
            }
            St::Double => {
                if c == '"' {
                    st = St::Normal;
                    last = Some(i);
                }
            }
            St::Block => {
                if c == '*' && next == Some('/') {
                    st = St::Normal;
                    k += 2;
                    continue;
                }
            }
        }
        k += 1;
    }
    (st, last, semis)
}

/// `sql` without the comments before its first word.
fn skip_leading_comments(sql: &str) -> &str {
    let mut s = sql.trim_start();
    loop {
        if let Some(r) = s.strip_prefix("--") {
            s = r.find('\n').map_or("", |p| &r[p + 1..]).trim_start();
        } else if let Some(r) = s.strip_prefix("/*") {
            s = r.find("*/").map_or("", |p| &r[p + 2..]).trim_start();
        } else {
            return s;
        }
    }
}

/// A PL/SQL block or unit: only `/` (or `.`) ends it.
pub(crate) fn is_plsql(sql: &str) -> bool {
    let up = scan::squash_upper(skip_leading_comments(sql));
    if up.starts_with("DECLARE") || up.starts_with("BEGIN") || up.starts_with("<<") {
        return !up.starts_with("BEGIN TRANSACTION");
    }
    let Some(r) = up.strip_prefix("CREATE ") else { return false };
    let r = r.strip_prefix("OR REPLACE ").unwrap_or(r);
    let r = r.strip_prefix("EDITIONABLE ").or_else(|| r.strip_prefix("NONEDITIONABLE ")).unwrap_or(r);
    ["PROCEDURE", "FUNCTION", "PACKAGE", "TRIGGER", "TYPE", "LIBRARY", "JAVA"].iter().any(|k| r.starts_with(k))
}

/// Whether only `/` (or `.`) ends `sql`: a block, a unit, or a query with
/// PL/SQL declarations.
fn ends_with_slash(sql: &str) -> bool {
    is_plsql(sql) || crate::sql::is_with_function(sql)
}

/// A query with declarations is sent without its own `;`.
fn without_query_semicolon(text: &str) -> &str {
    match text.strip_suffix(';') {
        Some(rest) if crate::sql::is_with_function(text) => rest.trim_end(),
        _ => text,
    }
}

/// The PL/SQL unit `sql` creates: (type, name), for SHOW ERRORS.
pub(crate) fn created_unit(sql: &str) -> Option<(String, String)> {
    let up = scan::squash_upper(skip_leading_comments(sql));
    let r = up.strip_prefix("CREATE ")?;
    let r = r.strip_prefix("OR REPLACE ").unwrap_or(r);
    let r = r.strip_prefix("EDITIONABLE ").or_else(|| r.strip_prefix("NONEDITIONABLE ")).unwrap_or(r);
    for kind in ["PACKAGE BODY", "TYPE BODY", "PROCEDURE", "FUNCTION", "PACKAGE", "TRIGGER", "TYPE"] {
        if let Some(rest) = r.strip_prefix(kind).and_then(|r| r.strip_prefix(' ')) {
            let name = rest.split(|c: char| c.is_whitespace() || c == '(').next()?.trim_matches('"').to_string();
            return Some((kind.to_string(), name));
        }
    }
    None
}

/// Splits `input` into SQL*Plus units.
pub(crate) fn scan(input: &str) -> Scan {
    let mut out = Scan::default();
    let mut buf = String::new();
    let mut st = St::Normal;
    let lines: Vec<&str> = input.split('\n').collect();
    let mut k = 0;
    while k < lines.len() {
        let line = lines[k].trim_end_matches('\r');
        k += 1;
        let t = line.trim();
        if buf.is_empty() && st == St::Normal {
            if t.is_empty() || t.starts_with("--") {
                continue;
            }
            if t == "/" {
                out.units.push(Unit::Sql { text: String::new(), end: End::Slash });
                continue;
            }
            if is_command(t) {
                let mut text = t.to_string();
                // A `-` at the end of a command line continues it.
                while text.ends_with('-') && k < lines.len() {
                    text.pop();
                    text.push(' ');
                    text.push_str(lines[k].trim());
                    k += 1;
                }
                let text = text.trim().trim_end_matches(';').trim_end().to_string();
                out.units.push(Unit::Command { text, before: String::new() });
                continue;
            }
        }
        if st == St::Normal {
            if t == "/" {
                out.units.push(Unit::Sql { text: without_query_semicolon(buf.trim()).to_string(), end: End::Slash });
                buf.clear();
                continue;
            }
            if t == "." || (t.is_empty() && !ends_with_slash(&buf)) {
                if !buf.trim().is_empty() {
                    out.units.push(Unit::Kept(buf.trim().to_string()));
                }
                buf.clear();
                continue;
            }
        }
        let (next, _, semis) = lex_line(line, st);
        st = next;
        let mut head = std::mem::take(&mut buf);
        if !head.is_empty() {
            head.push('\n');
        }
        // Every `;` in code ends a statement, also with more SQL after it on
        // the same line (issue: one line of INSERTs went to Oracle as one
        // statement), except in a PL/SQL block, which only `/` ends.
        let mut cut = 0;
        for p in semis {
            let stmt = format!("{head}{}", &line[cut..p]);
            if ends_with_slash(&stmt) {
                break;
            }
            if !stmt.trim().is_empty() {
                out.units.push(Unit::Sql { text: stmt.trim().to_string(), end: End::Semicolon });
            }
            head.clear();
            cut = p + 1;
        }
        let rest = &line[cut..];
        buf = if cut == 0 {
            head + rest
        } else {
            // What follows the last `;`: the next statement's start, or
            // only a comment (dropped, as after a final `;`).
            match lex_line(rest, St::Normal) {
                (St::Normal, None, _) => String::new(),
                _ => rest.trim_start().to_string(),
            }
        };
    }
    out.open = match st {
        St::Normal if ends_with_slash(&buf) => Open::Block,
        St::Normal => Open::None,
        St::Single | St::QQuote(_) => Open::Single,
        St::Double => Open::Double,
        St::Block => Open::Comment,
    };
    out.rest = buf;
    out
}

// ---------------------------------------------------------------------------
// Steps
// ---------------------------------------------------------------------------

pub(crate) fn parse(c: &mut Console, input: &str, script: bool) -> Vec<Step> {
    let s = scan(input);
    let mut steps = Vec::new();
    for u in s.units {
        match u {
            Unit::Sql { text, end } => {
                let text = if text.is_empty() && end == End::Slash {
                    match c.last.clone() {
                        Some(t) => t,
                        None => {
                            steps.push(Step::Error("SP2-0103: Nothing in SQL buffer to run.".into()));
                            continue;
                        }
                    }
                } else {
                    text
                };
                run_sql(c, text, &mut steps);
            }
            Unit::Command { text, .. } => {
                let (word, _) = scan::first_word(&text);
                let skip_subst = matches!(canonical(word, COMMANDS), Some("DEFINE" | "UNDEFINE" | "SET" | "REMARK"));
                let text = if skip_subst {
                    text
                } else {
                    match substitute(c, &text) {
                        Ok((t, _)) => t,
                        Err(e) => {
                            steps.push(e);
                            continue;
                        }
                    }
                };
                command(c, &text, &mut steps);
            }
            Unit::Kept(text) => c.last = Some(text),
        }
    }
    // A script's statement without `/` or `;` stays in the buffer.
    if script && !s.rest.trim().is_empty() {
        c.last = Some(s.rest.trim().to_string());
        // An unclosed block (no `/`), string or comment is told.
        if s.open != Open::None {
            steps.push(Step::Error(super::UNCLOSED.into()));
        }
    }
    steps
}

/// A statement from the buffer: substitution, VERIFY, bind variables.
fn run_sql(c: &mut Console, raw: String, steps: &mut Vec<Step>) {
    c.last = Some(raw.clone());
    let mut substituted = false;
    let text = match substitute(c, &raw) {
        Ok((t, true)) => {
            // VERIFY OFF: the result says what ran instead (decision 14).
            substituted = !c.settings.verify;
            if c.settings.verify {
                let mut v = Vec::new();
                for (n, (old, new)) in raw.lines().zip(t.lines()).enumerate() {
                    if old != new {
                        v.push(format!("old {:>3}: {old}", n + 1));
                        v.push(format!("new {:>3}: {new}", n + 1));
                    }
                }
                if !v.is_empty() {
                    steps.push(Step::Output(v.join("\n")));
                }
            }
            t
        }
        Ok((t, false)) => t,
        Err(e) => {
            steps.push(e);
            return;
        }
    };
    match with_binds(c, &text) {
        Ok(t) => {
            if t != text {
                // Wrapped for bind variables: the transaction lists the
                // statement as typed, not the wrapper.
                c.note_typed(&t, raw.trim());
            }
            if substituted {
                c.note_ran_as(&t, &text);
            }
            steps.push(Step::Sql { text: t, expanded: false, output: None })
        }
        Err(e) => steps.push(e),
    }
}

/// `&name` / `&&name` (and `&name.`) replaced by DEFINEs: the text and
/// whether anything changed.
fn substitute(c: &Console, text: &str) -> Result<(String, bool), Step> {
    let Some(ch) = c.settings.define else { return Ok((text.to_string(), false)) };
    if !text.contains(ch) {
        return Ok((text.to_string(), false));
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut changed = false;
    let mut i = 0;
    let name_char = |c: char| c.is_alphanumeric() || c == '_' || c == '#' || c == '$';
    while i < chars.len() {
        if chars[i] != ch {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        let mut j = i + 1;
        if chars.get(j) == Some(&ch) {
            j += 1;
        }
        let start = j;
        while j < chars.len() && name_char(chars[j]) {
            j += 1;
        }
        if j == start {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        let name: String = chars[start..j].iter().collect::<String>().to_ascii_uppercase();
        let Some(v) = c.vars.get(&name) else {
            return Err(Step::Error(format!(
                "Substitution variable {ch}{} has no value. Set it with DEFINE {} = value first, or SET DEFINE OFF to send {ch} as it is.",
                name.to_ascii_lowercase(),
                name.to_ascii_lowercase()
            )));
        };
        out.push_str(v);
        changed = true;
        if chars.get(j) == Some(&'.') {
            j += 1;
        }
        i = j;
    }
    Ok((out, changed))
}

/// Declared bind variables in `text`: replaced by their values in SQL; in
/// PL/SQL the block is wrapped so their new values come back through
/// DBMS_OUTPUT (see [`Console::server_output`]).
fn with_binds(c: &mut Console, text: &str) -> Result<String, Step> {
    if c.binds.is_empty() || !text.contains(':') {
        return Ok(text.to_string());
    }
    let plsql = is_plsql(text);
    let mut used: Vec<String> = Vec::new();
    let replaced = replace_binds(text, &mut |name| {
        let up = name.to_ascii_uppercase();
        let b = c.binds.get(&up)?;
        if !used.contains(&up) {
            used.push(up.clone());
        }
        Some(if plsql { format!("\"B_{up}\"") } else { literal(b) })
    });
    if used.is_empty() || !plsql {
        return Ok(replaced);
    }
    let mut decl = String::from("DECLARE\n");
    let mut back = String::new();
    for name in &used {
        let b = &c.binds[name];
        decl.push_str(&format!("  \"B_{name}\" {} := {};\n", b.kind, literal(b)));
        back.push_str(&format!(
            "  DBMS_OUTPUT.PUT_LINE(CHR(1) || '{name}' || CASE WHEN \"B_{name}\" IS NULL THEN CHR(3) ELSE CHR(2) || \"B_{name}\" END);\n"
        ));
    }
    c.binds_pending = true;
    Ok(format!("{decl}BEGIN\n{replaced}\n{back}END;"))
}

fn literal(b: &BindVar) -> String {
    match &b.value {
        None => "NULL".into(),
        Some(v) if b.numeric() => v.clone(),
        Some(v) => crate::sql::quote_literal_standard(v),
    }
}

/// `:name` outside strings and comments, replaced where `f` says.
fn replace_binds(text: &str, f: &mut dyn FnMut(&str) -> Option<String>) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    let mut st = St::Normal;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        match st {
            St::Normal => match c {
                '-' if next == Some('-') => {
                    let end = chars[i..].iter().position(|&c| c == '\n').map_or(chars.len(), |p| i + p);
                    out.extend(&chars[i..end]);
                    i = end;
                    continue;
                }
                '/' if next == Some('*') => st = St::Block,
                '\'' => st = St::Single,
                '"' => st = St::Double,
                ':' if next.is_some_and(|n| n.is_alphabetic()) && (i == 0 || chars[i - 1] != ':') => {
                    let mut j = i + 1;
                    while j < chars.len() && (chars[j].is_alphanumeric() || chars[j] == '_') {
                        j += 1;
                    }
                    let name: String = chars[i + 1..j].iter().collect();
                    if let Some(r) = f(&name) {
                        out.push_str(&r);
                        i = j;
                        continue;
                    }
                }
                _ => {}
            },
            St::Single if c == '\'' => st = St::Normal,
            St::Double if c == '"' => st = St::Normal,
            St::Block if c == '*' && next == Some('/') => {
                out.push_str("*/");
                st = St::Normal;
                i += 2;
                continue;
            }
            _ => {}
        }
        out.push(c);
        i += 1;
    }
    out
}

/// A script path: `.sql` added when it has no extension (as SQL*Plus does).
fn script_path(p: &str, ext: &str) -> std::path::PathBuf {
    let mut path = scan::path(p);
    if path.extension().is_none() {
        path.set_extension(ext);
    }
    path
}

fn on_off(v: &str) -> Option<bool> {
    match v.to_ascii_uppercase().as_str() {
        "ON" => Some(true),
        "OFF" => Some(false),
        _ => None,
    }
}

fn command(c: &mut Console, text: &str, steps: &mut Vec<Step>) {
    // `@file`, `@@file`, `!cmd`, `$cmd`.
    if let Some(r) = text.strip_prefix("@@") {
        return execute(c, r, true, steps);
    }
    if let Some(r) = text.strip_prefix('@') {
        return execute(c, r, false, steps);
    }
    if text.starts_with('!') || text.starts_with('$') {
        return steps.push(refuse_program(&text[..1]));
    }
    let (word, rest) = scan::first_word(text);
    let Some(name) = canonical(word, COMMANDS) else {
        return steps.push(Step::Unsupported { command: word.to_ascii_uppercase() });
    };
    match name {
        "START" => execute(c, rest, false, steps),
        "DESCRIBE" => match scan::args(rest).into_iter().next() {
            Some(a) => steps.push(Step::Meta(Meta::Describe { name: if a.quoted { format!("\"{}\"", a.text) } else { a.text }, verbose: false })),
            None => steps.push(Step::Error("SP2-0399: Usage: DESCRIBE [schema.]object[@db_link]".into())),
        },
        "EXECUTE" => {
            let stmt = rest.trim().trim_end_matches(';').trim();
            if stmt.is_empty() {
                return steps.push(Step::Error("SP2-0450: Usage: EXECUTE statement".into()));
            }
            let block = format!("BEGIN {stmt}; END;");
            run_exec(c, block, text.trim(), steps);
        }
        "PROMPT" => steps.push(Step::Output(rest.to_string())),
        "SET" => set(c, rest, steps),
        "SHOW" => show(c, rest, steps),
        "COLUMN" => column(c, rest, steps),
        "DEFINE" => define(c, rest, steps),
        "UNDEFINE" => {
            for a in scan::args(rest) {
                c.vars.remove(&a.text.to_ascii_uppercase());
            }
        }
        "VARIABLE" => variable(c, rest, steps),
        "PRINT" => print(c, rest, steps),
        "WHENEVER" => whenever(c, rest, steps),
        "SPOOL" => spool(c, rest, steps),
        "GET" => match scan::args(rest).into_iter().next() {
            Some(a) => steps.push(Step::File(FileOp::LoadStatement { path: script_path(&a.text, "sql") })),
            None => steps.push(Step::Error("SP2-0157: unable to open file: no name given".into())),
        },
        "SAVE" => {
            let a = scan::args(rest);
            let Some(file) = a.first() else { return steps.push(Step::Error("SP2-0108: The filename was not given.".into())) };
            let Some(text) = c.last.clone() else { return steps.push(Step::Error("SP2-0107: Nothing to save.".into())) };
            let append = a.get(1).is_some_and(|m| m.text.eq_ignore_ascii_case("APP") || m.text.eq_ignore_ascii_case("APPEND"));
            // SQL*Plus saves the buffer with the `/` that runs it.
            steps.push(Step::File(FileOp::WriteStatement { path: script_path(&file.text, "sql"), text: format!("{text}\n/\n"), append }));
        }
        "EDIT" => {
            if rest.is_empty() {
                steps.push(Step::Edit { text: c.last.clone().unwrap_or_default() });
            } else {
                steps.push(Step::Unsupported { command: "EDIT file".into() });
            }
        }
        "LOAD" => {
            let a = scan::args(rest);
            let a: Vec<_> = a.iter().filter(|x| !x.text.eq_ignore_ascii_case("TABLE")).collect();
            match (a.first(), a.get(1)) {
                (Some(t), Some(f)) => steps.push(Step::File(FileOp::ReadData {
                    path: scan::path(&f.text),
                    table: t.text.clone(),
                    columns: Vec::new(),
                    format: DataFormat { header: Header::Names, ..DataFormat::csv() },
                })),
                _ => steps.push(Step::Error("Usage: LOAD [schema.]table file.csv".into())),
            }
        }
        "HOST" => steps.push(refuse_program("HOST")),
        "CONNECT" | "DISCONNECT" => steps.push(refuse_connect(name)),
        "STARTUP" | "SHUTDOWN" | "RECOVER" | "ARCHIVE" => {
            let shown = if name == "ARCHIVE" { "ARCHIVE LOG" } else { name };
            steps.push(Step::Refused {
                command: shown.into(),
                why: format!("{shown} administers the database instance, which Jnana's terminal doesn't do."),
                instead: "Run it from SQL*Plus on the database server.".into(),
            });
        }
        "COPY" => steps.push(Step::Refused {
            command: "COPY".into(),
            why: "COPY moves data between databases through SQL*Plus, which Jnana's terminal doesn't do.".into(),
            instead: "Use INSERT … SELECT over a database link, or LOAD to read a CSV file.".into(),
        }),
        "EXIT" | "QUIT" => steps.push(Step::Quit),
        "HELP" => steps.push(Step::Output(HELP.trim_end().into())),
        "REMARK" => {}
        other => steps.push(Step::Unsupported { command: other.to_string() }),
    }
}

/// An EXEC block (bind variables applied).
/// `typed`: the command as typed (`exec :n := 41 + 1`), which the
/// transaction lists instead of the block.
fn run_exec(c: &mut Console, block: String, typed: &str, steps: &mut Vec<Step>) {
    match with_binds(c, &block) {
        Ok(t) => {
            c.note_typed(&t, typed);
            steps.push(Step::Sql { text: t, expanded: false, output: None })
        }
        Err(e) => steps.push(e),
    }
}

/// `@file args`: positional arguments become DEFINEs 1, 2, ….
fn execute(c: &mut Console, rest: &str, relative: bool, steps: &mut Vec<Step>) {
    let a = scan::args(rest);
    let Some(file) = a.first() else {
        return steps.push(Step::Error("SP2-1506: START, @ or @@ command has no arguments".into()));
    };
    for (n, arg) in a[1..].iter().enumerate() {
        c.vars.insert((n + 1).to_string(), arg.text.clone());
    }
    steps.push(Step::File(FileOp::Execute { path: script_path(&file.text, "sql"), relative }));
}

const SET_OPTIONS: &[(&str, usize)] = &[
    ("SERVEROUTPUT", 9), ("LINESIZE", 3), ("PAGESIZE", 5), ("TIMING", 4), ("FEEDBACK", 4), ("NULL", 4),
    ("DEFINE", 3), ("VERIFY", 3), ("SQLFORMAT", 9), ("HEADING", 3),
];

fn set(c: &mut Console, rest: &str, steps: &mut Vec<Step>) {
    let a = scan::args(rest);
    let mut i = 0;
    if a.is_empty() {
        return steps.push(Step::Error("SP2-0265: set option not given".into()));
    }
    while i < a.len() {
        let opt = &a[i].text;
        let value = a.get(i + 1).map(|v| v.text.clone());
        // SET SQLP[ROMPT]: the terminal draws its own prompt.
        if canonical(opt, &[("SQLPROMPT", 4)]).is_some() {
            return steps.push(Step::Unsupported { command: "SET SQLPROMPT".into() });
        }
        let Some(name) = canonical(opt, SET_OPTIONS) else {
            return steps.push(Step::Unsupported { command: format!("SET {}", opt.to_ascii_uppercase()) });
        };
        let s = &mut c.settings;
        let bad = |what: &str| Step::Error(format!("SP2-0268: {what} option not a valid number"));
        match name {
            "SERVEROUTPUT" => match value.as_deref().and_then(on_off) {
                Some(on) => {
                    s.serveroutput = on;
                    // SIZE n | UNLIMITED, FORMAT …: accepted, the size is unlimited.
                    return;
                }
                None => return steps.push(Step::Error("SP2-0265: serveroutput must be set to ON or OFF".into())),
            },
            "LINESIZE" => match value.as_deref().and_then(|v| v.parse::<usize>().ok()).filter(|n| (1..=32767).contains(n)) {
                Some(n) => s.linesize = n,
                None => return steps.push(bad("linesize")),
            },
            "PAGESIZE" => match value.as_deref().and_then(|v| v.parse::<usize>().ok()).filter(|n| *n <= 50000) {
                Some(n) => s.pagesize = n,
                None => return steps.push(bad("pagesize")),
            },
            "TIMING" => match value.as_deref().and_then(on_off) {
                Some(on) => s.timing = on,
                None => return steps.push(Step::Error("SP2-0265: timing must be set to ON or OFF".into())),
            },
            "FEEDBACK" => {
                let v = value.clone().unwrap_or_default();
                s.feedback = match (on_off(&v), v.parse::<usize>()) {
                    (Some(true), _) => Some(1),
                    (Some(false), _) => None,
                    (None, Ok(0)) => None,
                    (None, Ok(n)) => Some(n),
                    _ => return steps.push(Step::Error("SP2-0265: feedback must be set to ON, OFF or a number".into())),
                };
            }
            "NULL" => s.null = value.clone().unwrap_or_default(),
            "DEFINE" => {
                let v = value.clone().unwrap_or_default();
                s.define = match on_off(&v) {
                    Some(true) => Some('&'),
                    Some(false) => None,
                    None if v.chars().count() == 1 => v.chars().next(),
                    None => return steps.push(Step::Error("SP2-0272: define character cannot be alphanumeric or whitespace".into())),
                };
            }
            "VERIFY" => match value.as_deref().and_then(on_off) {
                Some(on) => s.verify = on,
                None => return steps.push(Step::Error("SP2-0265: verify must be set to ON or OFF".into())),
            },
            "HEADING" => match value.as_deref().and_then(on_off) {
                Some(on) => s.heading = on,
                None => return steps.push(Step::Error("SP2-0265: heading must be set to ON or OFF".into())),
            },
            "SQLFORMAT" => match value.as_deref().map(str::to_ascii_lowercase).as_deref() {
                None | Some("default") => s.sqlformat = SqlFormat::Default,
                Some("csv") => s.sqlformat = SqlFormat::Csv,
                Some("ansiconsole") => s.sqlformat = SqlFormat::Ansiconsole,
                Some(other) => return steps.push(Step::Unsupported { command: format!("SET SQLFORMAT {other}") }),
            },
            _ => {}
        }
        i += if value.is_some() { 2 } else { 1 };
    }
}

fn show(c: &mut Console, rest: &str, steps: &mut Vec<Step>) {
    let a = scan::args(rest);
    let Some(what) = a.first() else { return steps.push(Step::Error("SP2-0158: unknown SHOW option".into())) };
    let up = what.text.to_ascii_uppercase();
    let s = &c.settings;
    let line = |name: &str| -> Option<String> {
        Some(match name {
            "LINESIZE" => format!("linesize {}", s.linesize),
            "PAGESIZE" => format!("pagesize {}", s.pagesize),
            "TIMING" => format!("timing {}", if s.timing { "ON" } else { "OFF" }),
            "FEEDBACK" => match s.feedback {
                Some(n) => format!("FEEDBACK ON for {n} or more rows"),
                None => "feedback OFF".into(),
            },
            "NULL" => format!("null \"{}\"", s.null),
            "SERVEROUTPUT" => {
                if s.serveroutput { "serveroutput ON SIZE UNLIMITED FORMAT WORD_WRAPPED".into() } else { "serveroutput OFF".into() }
            }
            "DEFINE" => match s.define {
                Some(ch) => format!("define \"{ch}\" (hex {:02x})", ch as u32),
                None => "define OFF".into(),
            },
            "VERIFY" => format!("verify {}", if s.verify { "ON" } else { "OFF" }),
            "SQLFORMAT" => format!(
                "SQL Format : {}",
                match s.sqlformat {
                    SqlFormat::Csv => "csv",
                    SqlFormat::Ansiconsole => "ansiconsole",
                    SqlFormat::Default => "Default",
                }
            ),
            "HEADING" => format!("heading {}", if s.heading { "ON" } else { "OFF" }),
            _ => return None,
        })
    };
    if up == "USER" {
        return steps.push(Step::Meta(Meta::ShowUser));
    }
    if up.starts_with("ERR") {
        let object = match (a.get(1), a.get(2)) {
            (Some(t), Some(n)) => {
                let mut kind = t.text.to_ascii_uppercase();
                let mut name_at = 2;
                if (kind == "PACKAGE" || kind == "TYPE") && n.text.eq_ignore_ascii_case("BODY") {
                    kind.push_str(" BODY");
                    name_at = 3;
                }
                a.get(name_at).map(|n| (kind, n.text.to_ascii_uppercase()))
            }
            _ => None,
        };
        return steps.push(Step::Meta(Meta::ShowErrors { object }));
    }
    if up == "SPOOL" || up == "SPOO" || up == "SPO" {
        return steps.push(Step::Output(match &c.spool {
            Some(p) => format!("currently spooling to {}", p.display()),
            None => "not spooling currently".into(),
        }));
    }
    if up == "ALL" {
        let all: Vec<String> = SET_OPTIONS.iter().filter_map(|(n, _)| line(n)).collect();
        return steps.push(Step::Output(all.join("\n")));
    }
    match canonical(&up, SET_OPTIONS).and_then(line) {
        Some(l) => steps.push(Step::Output(l)),
        None => steps.push(Step::Unsupported { command: format!("SHOW {up}") }),
    }
}

fn column(c: &mut Console, rest: &str, steps: &mut Vec<Step>) {
    let a = scan::args(rest);
    let Some(name) = a.first() else {
        let list: Vec<String> = c.settings.columns.iter().map(|(n, f)| describe_column(n, f)).collect();
        return steps.push(Step::Output(list.join("\n\n")));
    };
    let key = name.text.to_ascii_uppercase();
    if a.len() == 1 {
        return steps.push(match c.settings.columns.get(&key) {
            Some(f) => Step::Output(describe_column(&key, f)),
            None => Step::Error(format!("SP2-0046: COLUMN '{}' not defined", name.text)),
        });
    }
    let mut f = c.settings.columns.get(&key).cloned().unwrap_or_default();
    let mut i = 1;
    while i < a.len() {
        let opt = a[i].text.to_ascii_uppercase();
        let value = a.get(i + 1).map(|v| v.text.clone());
        match opt.as_str() {
            o if o.starts_with("FOR") => {
                let Some(v) = value else { return steps.push(Step::Error("SP2-0082: no COLUMN FORMAT given".into())) };
                f.format = Some(v.to_ascii_uppercase());
                i += 2;
            }
            o if o.starts_with("HEA") => {
                f.heading = value;
                i += 2;
            }
            "NULL" => {
                f.null = value;
                i += 2;
            }
            o if o.starts_with("CLE") => {
                c.settings.columns.remove(&key);
                return;
            }
            other => return steps.push(Step::Unsupported { command: format!("COLUMN … {other}") }),
        }
    }
    c.settings.columns.insert(key, f);
}

fn describe_column(name: &str, f: &ColumnFormat) -> String {
    let mut out = format!("COLUMN   {name} ON");
    if let Some(h) = &f.heading {
        out.push_str(&format!("\nHEADING  '{h}'"));
    }
    if let Some(fmt) = &f.format {
        out.push_str(&format!("\nFORMAT   {fmt}"));
    }
    if let Some(n) = &f.null {
        out.push_str(&format!("\nNULL     '{n}'"));
    }
    out
}

fn define(c: &mut Console, rest: &str, steps: &mut Vec<Step>) {
    let shown = |n: &str, v: &str| format!("DEFINE {:<15} = \"{v}\" (CHAR)", n);
    if rest.is_empty() {
        let list: Vec<String> = c.vars.iter().map(|(n, v)| shown(n, v)).collect();
        return steps.push(Step::Output(list.join("\n")));
    }
    match rest.split_once('=') {
        Some((n, v)) => {
            let v = v.trim();
            let v = v.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')).or_else(|| v.strip_prefix('"').and_then(|v| v.strip_suffix('"'))).unwrap_or(v);
            c.vars.insert(n.trim().to_ascii_uppercase(), v.to_string());
        }
        None => {
            let n = rest.trim().to_ascii_uppercase();
            steps.push(match c.vars.get(&n) {
                Some(v) => Step::Output(shown(&n, v)),
                None => Step::Error(format!("SP2-0135: symbol {} is UNDEFINED", rest.trim().to_ascii_lowercase())),
            });
        }
    }
}

const BIND_TYPES: &[&str] = &["NUMBER", "CHAR", "NCHAR", "VARCHAR2", "NVARCHAR2", "CLOB", "NCLOB", "BINARY_FLOAT", "BINARY_DOUBLE"];

fn variable(c: &mut Console, rest: &str, steps: &mut Vec<Step>) {
    let shown = |n: &str, b: &BindVar| format!("variable   {n}\ndatatype   {}", b.kind);
    let (name, kind) = scan::first_word(rest);
    if name.is_empty() {
        let list: Vec<String> = c.binds.iter().map(|(n, b)| shown(n, b)).collect();
        return steps.push(Step::Output(list.join("\n\n")));
    }
    let key = name.to_ascii_uppercase();
    if kind.is_empty() {
        return steps.push(match c.binds.get(&key) {
            Some(b) => Step::Output(shown(&key, b)),
            None => Step::Error(format!("SP2-0553: Bind variable \"{key}\" not declared.")),
        });
    }
    let (kind, init) = match kind.split_once('=') {
        Some((k, v)) => (k.trim(), Some(v.trim().trim_matches('\'').to_string())),
        None => (kind.trim(), None),
    };
    let kind = scan::squash_upper(kind).replace(' ', "");
    let base = kind.split('(').next().unwrap_or("");
    if base == "REFCURSOR" {
        return steps.push(Step::Unsupported { command: "VARIABLE … REFCURSOR".into() });
    }
    if !BIND_TYPES.contains(&base) {
        return steps.push(Step::Error(format!("Usage: VAR[IABLE] [ <variable> [ NUMBER | CHAR | CHAR (n) | VARCHAR2 (n) | CLOB | BINARY_FLOAT | BINARY_DOUBLE ] ] (not {kind})")));
    }
    let kind = match base {
        "VARCHAR2" | "NVARCHAR2" | "CHAR" | "NCHAR" if !kind.contains('(') => format!("{base}(1)"),
        _ => kind.clone(),
    };
    c.binds.insert(key, BindVar { kind, value: init });
}

fn print(c: &mut Console, rest: &str, steps: &mut Vec<Step>) {
    let names: Vec<String> = if rest.trim().is_empty() {
        c.binds.keys().cloned().collect()
    } else {
        scan::args(rest).into_iter().map(|a| a.text.trim_start_matches(':').to_ascii_uppercase()).collect()
    };
    let mut out = Vec::new();
    for n in names {
        match c.binds.get(&n) {
            None => {
                steps.push(Step::Error(format!("SP2-0552: Bind variable \"{n}\" not declared.")));
                return;
            }
            Some(b) => {
                let v = b.value.clone().unwrap_or_else(|| c.settings.null.clone());
                let w = if b.numeric() { c.settings.numwidth.max(n.len()).max(v.len()) } else { n.len().max(scan::width(&v)) };
                let (h, val) = if b.numeric() { (scan::pad_left(&n, w), scan::pad_left(&v, w)) } else { (scan::pad_right(&n, w), scan::pad_right(&v, w)) };
                out.push(scan::trim_lines(&format!("{h}\n{}\n{val}", "-".repeat(w))));
            }
        }
    }
    steps.push(Step::Output(out.join("\n\n")));
}

fn whenever(c: &mut Console, rest: &str, steps: &mut Vec<Step>) {
    let a: Vec<String> = scan::args(rest).into_iter().map(|a| a.text.to_ascii_uppercase()).collect();
    if a.first().map(String::as_str) != Some("SQLERROR") {
        return steps.push(Step::Unsupported { command: format!("WHENEVER {}", a.first().cloned().unwrap_or_default()) });
    }
    let end = |w: Option<&String>| match w.map(String::as_str) {
        Some("COMMIT") => Some(EndTxn::Commit),
        Some("ROLLBACK") => Some(EndTxn::Rollback),
        _ => None,
    };
    match a.get(1).map(String::as_str) {
        Some("EXIT") => {
            // EXIT [SUCCESS | FAILURE | WARNING | n | SQL.SQLCODE] [COMMIT | ROLLBACK]; COMMIT by default.
            let then = a[2..].iter().find_map(|w| end(Some(w))).or(Some(EndTxn::Commit));
            c.on_error = OnError::Stop { then };
        }
        Some("CONTINUE") => c.on_error = OnError::Continue,
        _ => steps.push(Step::Error("SP2-0591: Unable to parse WHENEVER SQLERROR: use EXIT or CONTINUE".into())),
    }
}

fn spool(c: &mut Console, rest: &str, steps: &mut Vec<Step>) {
    let a = scan::args(rest);
    match a.first() {
        None => steps.push(Step::Output(match &c.spool {
            Some(p) => format!("currently spooling to {}", p.display()),
            None => "not spooling currently".into(),
        })),
        Some(f) if !f.quoted && f.text.eq_ignore_ascii_case("OFF") => {
            if c.spool.take().is_none() {
                steps.push(Step::Output("not spooling currently".into()));
            } else {
                steps.push(Step::File(FileOp::WriteOutput { path: None, append: false }));
            }
        }
        Some(f) => {
            let append = a.get(1).is_some_and(|m| m.text.eq_ignore_ascii_case("APP") || m.text.eq_ignore_ascii_case("APPEND"));
            let path = script_path(&f.text, "lst");
            c.spool = Some(path.clone());
            steps.push(Step::File(FileOp::WriteOutput { path: Some(path), append }));
        }
    }
}

const HELP: &str = r#"Commands in Jnana's terminal (SQL*Plus and SQLcl):

 /                      run the SQL buffer
 @file, @@file, START   run a script (@@: relative to the running script)
 DESCRIBE object        list a table's or view's columns
 EXEC[UTE] statement    run one PL/SQL statement
 PROMPT text            show text
 SET option value       SERVEROUTPUT, LINESIZE, PAGESIZE, TIMING, FEEDBACK,
                        NULL, DEFINE, VERIFY, SQLFORMAT (csv | default)
 SHOW option            USER, ERRORS, and the SET options
 COLUMN c FORMAT f      column format (a20, 999,999.99), HEADING, NULL, CLEAR
 DEFINE, UNDEFINE       substitution variables (&name)
 VARIABLE, PRINT        bind variables (:name)
 WHENEVER SQLERROR      EXIT [COMMIT | ROLLBACK] | CONTINUE
 SPOOL file | OFF       write output to a file
 GET file, SAVE file    read a statement into the prompt, write the buffer
 LOAD table file.csv    load a CSV file into a table (SQLcl)
 EDIT                   open the buffer in the scratch tab
 EXIT, QUIT             close this terminal tab

Jnana's terminal runs SQL only: HOST, ! and $ are refused."#;
