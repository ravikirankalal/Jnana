//! The mysql / mariadb client: reading input (the delimiter, `\G`, `\g`,
//! client commands) and its commands.

use super::data::{DataFormat, DataKind, Header};
use super::scan::{self, End, Open, Scan, Unit};
use super::{Console, FileOp, Meta, Step, refuse_connect, refuse_program};

/// The client's commands: long name, short letter, whether the argument
/// runs to the end of the line.
const COMMANDS: &[(&str, char, bool)] = &[
    ("?", '?', false),
    ("charset", 'C', true),
    ("clear", 'c', false),
    ("connect", 'r', true),
    ("delimiter", 'd', true),
    ("edit", 'e', false),
    ("ego", 'G', false),
    ("exit", 'q', false),
    ("go", 'g', false),
    ("help", 'h', true),
    ("nopager", 'n', false),
    ("notee", 't', false),
    ("nowarning", 'w', false),
    ("pager", 'P', true),
    ("print", 'p', false),
    ("prompt", 'R', true),
    ("quit", 'q', false),
    ("rehash", '#', false),
    ("source", '.', true),
    ("status", 's', false),
    ("system", '!', true),
    ("tee", 'T', true),
    ("use", 'u', true),
    ("warnings", 'W', false),
    ("resetconnection", 'x', false),
    ("query_attributes", '\0', true),
];

fn long_command(word: &str) -> Option<&'static (&'static str, char, bool)> {
    let w = word.to_ascii_lowercase();
    COMMANDS.iter().find(|(n, _, _)| *n == w)
}

fn short_command(c: char) -> Option<&'static (&'static str, char, bool)> {
    COMMANDS.iter().find(|(_, s, _)| *s == c && c != '\0')
}

#[derive(Clone, Copy, PartialEq)]
enum St {
    Normal,
    Quote(char),
    Block,
}

/// Splits `input` as the client does, with `delimiter` (a `delimiter`
/// line changes it for the text after it).
pub(crate) fn scan(input: &str, delimiter: &str) -> Scan {
    let mut delimiter = delimiter.to_string();
    let chars: Vec<char> = input.chars().collect();
    let mut out = Scan::default();
    let mut buf = String::new();
    let mut st = St::Normal;
    let mut i = 0;
    let starts = |i: usize, s: &str| -> bool {
        !s.is_empty() && s.chars().enumerate().all(|(k, c)| chars.get(i + k).is_some_and(|x| x.eq_ignore_ascii_case(&c)))
    };
    while i < chars.len() {
        let c = chars[i];
        // A client command: the first word of a line on an empty buffer.
        if st == St::Normal && buf.trim().is_empty() && (i == 0 || chars[i - 1] == '\n' || buf.chars().all(char::is_whitespace)) {
            let end = chars[i..].iter().position(|&c| c == '\n').map_or(chars.len(), |p| i + p);
            let line: String = chars[i..end].iter().collect();
            let (word, _) = scan::first_word(&line);
            let word = word.trim_end_matches(';');
            if !word.is_empty()
                && let Some((name, _, _)) = long_command(word)
                && !(*name == "help" && line.trim_start()[4..].trim_start().starts_with('\''))
            {
                let mut text = line.trim().to_string();
                if *name != "delimiter" {
                    if let Some(t) = text.strip_suffix(delimiter.as_str()) {
                        text = t.trim_end().to_string();
                    }
                } else if let Some(d) = scan::args(&text[9..]).first() {
                    delimiter = d.text.clone();
                }
                if *name == "go" || *name == "ego" {
                    // Runs nothing on its own (the buffer is empty).
                } else {
                    out.units.push(Unit::Command { text, before: String::new() });
                }
                buf.clear();
                i = end + 1;
                continue;
            }
        }
        match st {
            St::Normal => {
                // Under `;`, a compound statement's own `;`s don't end it.
                if starts(i, &delimiter) && !(delimiter == ";" && crate::sql::semicolon_inside(&buf, &crate::engine::mysql::dialect::LEX)) {
                    let text = buf.trim().to_string();
                    if !text.is_empty() {
                        out.units.push(Unit::Sql { text, end: End::Semicolon });
                    }
                    buf.clear();
                    i += delimiter.chars().count();
                    continue;
                }
                match c {
                    '#' => {
                        let end = chars[i..].iter().position(|&c| c == '\n').map_or(chars.len(), |p| i + p);
                        if !buf.trim().is_empty() {
                            buf.extend(&chars[i..end]);
                        }
                        i = end;
                        continue;
                    }
                    '-' if chars.get(i + 1) == Some(&'-') && chars.get(i + 2).is_none_or(|c| c.is_whitespace()) => {
                        let end = chars[i..].iter().position(|&c| c == '\n').map_or(chars.len(), |p| i + p);
                        if !buf.trim().is_empty() {
                            buf.extend(&chars[i..end]);
                        }
                        i = end;
                        continue;
                    }
                    '/' if chars.get(i + 1) == Some(&'*') => {
                        st = St::Block;
                        buf.push_str("/*");
                        i += 2;
                        continue;
                    }
                    '\'' | '"' | '`' => {
                        st = St::Quote(c);
                        buf.push(c);
                    }
                    '\\' => {
                        let Some(&letter) = chars.get(i + 1) else {
                            buf.push(c);
                            i += 1;
                            continue;
                        };
                        match letter {
                            'G' | 'g' => {
                                let text = buf.trim().to_string();
                                if !text.is_empty() {
                                    out.units.push(Unit::Sql { text, end: End::Go { expanded: letter == 'G' } });
                                }
                                buf.clear();
                                i += 2;
                                continue;
                            }
                            'c' => {
                                buf.clear();
                                i += 2;
                                continue;
                            }
                            _ => match short_command(letter) {
                                Some((name, _, takes_line)) => {
                                    let (arg, next) = if *takes_line {
                                        let end = chars[i..].iter().position(|&c| c == '\n').map_or(chars.len(), |p| i + p);
                                        (chars[i + 2..end].iter().collect::<String>(), end + 1)
                                    } else {
                                        (String::new(), i + 2)
                                    };
                                    let mut arg = arg.trim().to_string();
                                    if *name != "delimiter" {
                                        if let Some(t) = arg.strip_suffix(delimiter.as_str()) {
                                            arg = t.trim_end().to_string();
                                        }
                                    } else if let Some(d) = scan::args(&arg).first() {
                                        delimiter = d.text.clone();
                                    }
                                    let text = if arg.is_empty() { name.to_string() } else { format!("{name} {arg}") };
                                    let before = std::mem::take(&mut buf).trim().to_string();
                                    out.units.push(Unit::Command { text, before });
                                    i = next;
                                    continue;
                                }
                                None => {
                                    let before = std::mem::take(&mut buf).trim().to_string();
                                    out.units.push(Unit::Command { text: format!("\\{letter}"), before });
                                    i += 2;
                                    continue;
                                }
                            },
                        }
                    }
                    _ => buf.push(c),
                }
            }
            St::Quote(q) => {
                buf.push(c);
                if c == '\\' && q != '`' {
                    if let Some(&n) = chars.get(i + 1) {
                        buf.push(n);
                        i += 2;
                        continue;
                    }
                } else if c == q {
                    if chars.get(i + 1) == Some(&q) {
                        buf.push(q);
                        i += 2;
                        continue;
                    }
                    st = St::Normal;
                }
            }
            St::Block => {
                if c == '*' && chars.get(i + 1) == Some(&'/') {
                    buf.push_str("*/");
                    st = St::Normal;
                    i += 2;
                    continue;
                }
                buf.push(c);
            }
        }
        i += 1;
    }
    out.open = match st {
        St::Normal => Open::None,
        St::Quote('\'') => Open::Single,
        St::Quote('"') => Open::Double,
        St::Quote(_) => Open::Backtick,
        St::Block => Open::Comment,
    };
    out.rest = buf;
    out
}

pub(crate) fn parse(c: &mut Console, input: &str, script: bool) -> Vec<Step> {
    let s = scan(input, &c.delimiter);
    let mut steps = Vec::new();
    for u in s.units {
        match u {
            // `select 1; select 2 //` with another delimiter is one step, as
            // the client sends it: the session runs its statements one by one
            // and stops at the first error ([`statements`]); each result set
            // prints on its own (`Meta::MoreResults`).
            Unit::Sql { text, end } => steps.push(sql(text, matches!(end, End::Go { expanded: true }))),
            Unit::Command { text, before } => command(c, &text, before, &mut steps),
            Unit::Kept(text) => steps.push(Step::Input(text)),
        }
    }
    let rest = s.rest.trim();
    if !rest.is_empty() {
        let unclosed = c.delimiter == ";" && crate::sql::semicolon_inside(rest, &crate::engine::mysql::dialect::LEX);
        steps.push(if !script {
            Step::Input(rest.to_string())
        } else if unclosed {
            Step::Error(super::UNCLOSED.into())
        } else {
            sql(rest.to_string(), false)
        });
    }
    steps
}

/// The statements in one step's text, which another `delimiter` ended:
/// split at `;` where `;` ends a statement (the server runs them in turn
/// and stops at the first error). A stored program (`CREATE PROCEDURE …
/// BEGIN … END`) and a compound statement (`BEGIN NOT ATOMIC`, `IF`,
/// `LOOP`, a label…) stay whole: their `;`s are inside the body.
pub(crate) fn statements(text: &str) -> Vec<String> {
    if !text.contains(';') {
        return vec![text.to_string()];
    }
    let up = scan::squash_upper(text);
    let first = up.split(' ').next().unwrap_or("");
    if matches!(first, "IF" | "CASE" | "LOOP" | "WHILE" | "REPEAT" | "DECLARE" | "FOR") || first.ends_with(':') || up.contains("BEGIN NOT ATOMIC") {
        return vec![text.to_string()];
    }
    let parts = crate::sql::split_statements(text, crate::Engine::MySql);
    if parts.len() > 1 { parts } else { vec![text.to_string()] }
}

fn sql(text: String, expanded: bool) -> Step {
    let up = scan::squash_upper(&text);
    if up.starts_with("LOAD DATA") && (up.contains(" LOCAL INFILE ") || up.contains(" LOCAL INFILE'")) {
        return load_data(&text);
    }
    Step::Sql { text, expanded, output: None }
}

fn command(c: &mut Console, text: &str, before: String, steps: &mut Vec<Step>) {
    let (word, arg) = scan::first_word(text);
    let name = word.to_ascii_lowercase();
    let mut keep_buffer = true;
    match name.as_str() {
        "use" => {
            let db = arg.trim_end_matches(';').trim();
            if db.is_empty() {
                steps.push(Step::Error("USE must be followed by a database name".into()));
            } else {
                steps.push(Step::Sql { text: format!("USE {db}"), expanded: false, output: None });
            }
        }
        "source" => match scan::args(arg).into_iter().next() {
            Some(a) => steps.push(Step::File(FileOp::Execute { path: scan::path(&a.text), relative: false })),
            None => steps.push(Step::Error("Usage: \\. <filename> | source <filename>".into())),
        },
        "warnings" => {
            c.warnings = true;
            steps.push(Step::Output("Show warnings enabled.".into()));
        }
        "nowarning" => {
            c.warnings = false;
            steps.push(Step::Output("Show warnings disabled.".into()));
        }
        "status" => steps.push(Step::Meta(Meta::Status)),
        "help" | "?" => {
            if arg.is_empty() {
                steps.push(Step::Output(HELP.trim_end().into()));
            } else {
                // The server's help tables, as the client asks them.
                let topic = arg.trim_matches(|c| c == '\'' || c == '"');
                steps.push(Step::Sql { text: format!("HELP '{}'", topic.replace('\'', "''")), expanded: false, output: None });
            }
        }
        "delimiter" => match scan::args(arg).into_iter().next() {
            Some(d) if !d.text.contains('\\') => c.delimiter = d.text,
            Some(_) => steps.push(Step::Error("DELIMITER cannot contain a backslash character".into())),
            None => steps.push(Step::Error("DELIMITER must be followed by a 'delimiter' character or string".into())),
        },
        "tee" => match scan::args(arg).into_iter().next() {
            Some(a) => {
                steps.push(Step::Output(format!("Logging to file '{}'", a.text)));
                steps.push(Step::File(FileOp::WriteOutput { path: Some(scan::path(&a.text)), append: true }));
            }
            None => steps.push(Step::Error("No outfile specified!".into())),
        },
        "notee" => {
            steps.push(Step::File(FileOp::WriteOutput { path: None, append: true }));
            steps.push(Step::Output("Outfile disabled.".into()));
        }
        "edit" => {
            keep_buffer = false;
            let text = if before.is_empty() { c.last.clone().unwrap_or_default() } else { before.clone() };
            steps.push(Step::Edit { text });
        }
        "quit" | "exit" => {
            keep_buffer = false;
            steps.push(Step::Quit);
        }
        "clear" => keep_buffer = false,
        "system" => steps.push(refuse_program("system")),
        "pager" => steps.push(Step::Refused {
            command: "pager".into(),
            why: "pager sends output through a program, and this terminal never starts programs.".into(),
            instead: "Long results page inside their block. To keep the output, write it to a file instead: tee out.txt".into(),
        }),
        "nopager" => steps.push(Step::Output("PAGER set to stdout".into())),
        "connect" => steps.push(refuse_connect("connect")),
        // `prompt …`, `\R …`: the terminal draws its own prompt.
        "prompt" => steps.push(Step::Unsupported { command: "prompt".into() }),
        _ => steps.push(Step::Unsupported { command: if word.starts_with('\\') { word.to_string() } else { name } }),
    }
    if keep_buffer && !before.is_empty() {
        steps.push(Step::Input(before));
    }
}

/// `LOAD DATA LOCAL INFILE 'file' INTO TABLE t [FIELDS …] [LINES …]
/// [IGNORE n LINES] [(col, …)]`.
fn load_data(text: &str) -> Step {
    let a = scan::args(text);
    let word = |i: usize| a.get(i).map(|x| if x.quoted { String::new() } else { x.text.to_ascii_uppercase() }).unwrap_or_default();
    let Some(file_at) = a.iter().position(|x| x.quoted) else {
        return Step::Error("LOAD DATA LOCAL INFILE needs a file name in quotes".into());
    };
    let path = scan::path(&a[file_at].text);
    let mut i = file_at + 1;
    if matches!(word(i).as_str(), "REPLACE" | "IGNORE") {
        return Step::Unsupported { command: format!("LOAD DATA … {}", word(i)) };
    }
    if word(i) != "INTO" || word(i + 1) != "TABLE" {
        return Step::Error("LOAD DATA LOCAL INFILE 'file' INTO TABLE name …".into());
    }
    i += 2;
    let Some(table_arg) = a.get(i) else { return Step::Error("LOAD DATA: no table".into()) };
    // `t(a,b)` written without a space.
    let (table, mut columns) = super::pg::table_columns(&table_arg.text);
    i += 1;
    let mut f = DataFormat { kind: DataKind::Text, ..DataFormat::text() };
    let quoted_value = |i: usize| a.get(i).filter(|x| x.quoted).map(|x| unescape(&x.text));
    while i < a.len() {
        match word(i).as_str() {
            "FIELDS" | "COLUMNS" | "LINES" => {}
            "TERMINATED" if word(i + 1) == "BY" => {
                if let Some(v) = quoted_value(i + 2) {
                    // FIELDS TERMINATED BY (lines always end at newlines here).
                    if v != "\n" && v != "\r\n" {
                        f.delimiter = v.chars().next().unwrap_or('\t');
                    }
                }
                i += 2;
            }
            "OPTIONALLY" => {}
            "ENCLOSED" if word(i + 1) == "BY" => {
                f.quote = quoted_value(i + 2).and_then(|v| v.chars().next());
                if f.quote.is_some() {
                    f.kind = DataKind::Csv;
                }
                i += 2;
            }
            "ESCAPED" if word(i + 1) == "BY" => {
                f.escape = quoted_value(i + 2).and_then(|v| v.chars().next());
                i += 2;
            }
            "STARTING" => i += 2,
            "IGNORE" => {
                f.skip = a.get(i + 1).and_then(|x| x.text.parse().ok()).unwrap_or(0);
                i += 2;
            }
            "SET" => return Step::Unsupported { command: "LOAD DATA … SET".into() },
            "CHARACTER" => i += 2,
            _ => {
                let t = &a[i].text;
                if t.starts_with('(') {
                    let rest: Vec<&str> = a[i..].iter().map(|x| x.text.as_str()).collect();
                    let list = rest.join(" ");
                    columns = list.trim_start_matches('(').split(')').next().unwrap_or("").split(',').map(|c| c.trim().to_string()).filter(|c| !c.is_empty()).collect();
                    break;
                }
            }
        }
        i += 1;
    }
    f.header = Header::None;
    Step::File(FileOp::ReadData { path, table, columns, format: f })
}

/// A MySQL string's escapes (`'\t'`, `'\n'`).
fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some('t') => out.push('\t'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some(o) => out.push(o),
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

const HELP: &str = r#"List of all client commands:
Note that all text commands must be first on line and end with ';'
?         (\?) Synonym for `help'.
delimiter (\d) Set statement delimiter.
edit      (\e) Edit the statement in the scratch tab.
ego       (\G) Send command to the server, display result vertically.
exit      (\q) Close this terminal tab. Same as quit.
go        (\g) Send command to the server.
help      (\h) Display this help.
notee     (\t) Don't write into outfile.
nowarning (\w) Don't show warnings after every statement.
quit      (\q) Close this terminal tab.
source    (\.) Execute an SQL script file. Takes a file name as an argument.
status    (\s) Get status information from the server.
tee       (\T) Set outfile [to_outfile]. Append everything into given outfile.
use       (\u) Use another database. Takes database name as argument.
warnings  (\W) Show warnings after every statement.

For server side help, type 'help contents'

Jnana's terminal runs SQL only: system (\!) and pager (\P) are refused."#;
