//! What the check found: one table of type and way, and every difference,
//! the gravest first.
//!
//! Not here: finding anything (`read`, `write`, `out`, `query`, `catalog`).

use std::collections::BTreeMap;
use std::fmt::Write as _;

use super::spec::Expected;

/// A way a value travels. In this order in the table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Way {
    Shown,
    Literal,
    Edit,
    Undo,
    Key,
    Sql,
    Csv,
    Json,
    Filter,
    Sort,
    Name,
    Grid,
}

const WAYS: [(Way, &str); 12] = [
    (Way::Shown, "shown"),
    (Way::Literal, "literal"),
    (Way::Edit, "edit"),
    (Way::Undo, "undo"),
    (Way::Key, "key"),
    (Way::Sql, "sql"),
    (Way::Csv, "csv"),
    (Way::Json, "json"),
    (Way::Filter, "filter"),
    (Way::Sort, "sort"),
    (Way::Name, "name"),
    (Way::Grid, "grid"),
];

impl Way {
    fn word(self) -> &'static str {
        WAYS.iter().find(|(w, _)| *w == self).map(|(_, s)| *s).unwrap_or("?")
    }

    /// 0: a wrong value written; 1: a wrong value shown; 2: a wrong name.
    fn gravity(self) -> u8 {
        match self {
            Way::Literal | Way::Edit | Way::Undo | Way::Key | Way::Sql => 0,
            Way::Shown | Way::Csv | Way::Json | Way::Filter | Way::Sort => 1,
            Way::Name | Way::Grid => 2,
        }
    }
}

/// Worst last.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Verdict {
    NotApplicable,
    Ok,
    Documented,
    CantAndSaysSo,
    Differs,
}

struct Line {
    cant: bool,
    way: Way,
    ty: String,
    value: String,
    server: String,
    jnana: String,
}

#[derive(Default)]
pub struct Report {
    expected: &'static [Expected],
    /// Types in the order first seen.
    types: Vec<String>,
    cells: BTreeMap<(String, Way), Verdict>,
    lines: Vec<Line>,
    documented: BTreeMap<(String, &'static str), String>,
    /// Built-in types with no row.
    pub uncovered: Vec<String>,
    /// Fixtures the server itself refused, and other trouble of the check.
    pub trouble: Vec<String>,
    pub notes: Vec<String>,
}

/// Long values cut for reading, with their length.
pub fn short(text: &str) -> String {
    let n = text.chars().count();
    let text = jnana_db::stand_in_words(text).replace('\n', "\\n").replace('\r', "\\r").replace('\t', "\\t").replace('\0', "\\0");
    if n <= 100 { text } else { format!("{}… ({n} characters)", text.chars().take(100).collect::<String>()) }
}

pub fn shown(value: Option<&str>) -> String {
    value.map(|v| format!("[{}]", short(v))).unwrap_or_else(|| "NULL".into())
}

impl Report {
    pub fn new(expected: &'static [Expected]) -> Report {
        Report { expected, ..Report::default() }
    }

    fn set(&mut self, ty: &str, way: Way, verdict: Verdict) {
        if !self.types.iter().any(|t| t == ty) {
            self.types.push(ty.to_string());
        }
        let cell = self.cells.entry((ty.to_string(), way)).or_insert(Verdict::NotApplicable);
        *cell = (*cell).max(verdict);
    }

    pub fn ok(&mut self, ty: &str, way: Way) {
        self.set(ty, way, Verdict::Ok);
    }

    pub fn not_applicable(&mut self, ty: &str, way: Way) {
        self.set(ty, way, Verdict::NotApplicable);
    }

    pub fn differs(&mut self, ty: &str, way: Way, value: &str, server: impl Into<String>, jnana: impl Into<String>) {
        let found = self.expected.iter().find(|e| {
            e.way == way && (e.ty == "*" || e.ty == ty) && (e.value == "*" || value.starts_with(e.value))
        });
        if let Some(e) = found {
            self.documented.insert((ty.to_string(), way.word()), e.why.to_string());
            self.set(ty, way, Verdict::Documented);
            return;
        }
        self.set(ty, way, Verdict::Differs);
        self.line(false, ty, way, value, server.into(), jnana.into());
    }

    /// Jnana can't, and says so.
    pub fn cant(&mut self, ty: &str, way: Way, value: &str, server: impl Into<String>, jnana: impl Into<String>) {
        self.set(ty, way, Verdict::CantAndSaysSo);
        self.line(true, ty, way, value, server.into(), jnana.into());
    }

    fn line(&mut self, cant: bool, ty: &str, way: Way, value: &str, server: String, jnana: String) {
        self.lines.push(Line { cant, way, ty: ty.into(), value: value.into(), server, jnana });
    }

    pub fn failed(&self) -> bool {
        self.lines.iter().any(|l| !l.cant) || !self.uncovered.is_empty() || !self.trouble.is_empty()
    }

    pub fn render(&self) -> String {
        let mut out = String::new();
        let width = self.types.iter().map(String::len).max().unwrap_or(4).max(4);
        let _ = write!(out, "\n{:width$}", "type");
        for (_, word) in WAYS {
            let _ = write!(out, " {word:7}");
        }
        out.push('\n');
        for ty in &self.types {
            let _ = write!(out, "{ty:width$}");
            for (way, _) in WAYS {
                let mark = match self.cells.get(&(ty.clone(), way)) {
                    Some(Verdict::Ok) => "ok",
                    Some(Verdict::Documented) => "doc",
                    Some(Verdict::CantAndSaysSo) => "cant",
                    Some(Verdict::Differs) => "DIFFERS",
                    Some(Verdict::NotApplicable) => "n/a",
                    None => "-",
                };
                let _ = write!(out, " {mark:7}");
            }
            out.push('\n');
        }
        let mut lines: Vec<&Line> = self.lines.iter().collect();
        lines.sort_by_key(|l| (l.cant, l.way.gravity(), l.way, l.ty.clone()));
        let _ = writeln!(out, "\nDifferences ({}), then what Jnana says it can't ({}):", lines.iter().filter(|l| !l.cant).count(), lines.iter().filter(|l| l.cant).count());
        for l in lines {
            let kind = if l.cant { "cant" } else { "DIFFERS" };
            let _ = writeln!(out, "  {kind} {} / {} / {}\n      server: {}\n      jnana:  {}", l.way.word(), l.ty, l.value, l.server, l.jnana);
        }
        if !self.documented.is_empty() {
            out.push_str("\nDocumented differences:\n");
            for ((ty, way), why) in &self.documented {
                let _ = writeln!(out, "  {way} / {ty}: {why}");
            }
        }
        for (title, list) in [("Types with no row in the table", &self.uncovered), ("Trouble in the check itself", &self.trouble), ("Notes", &self.notes)] {
            if !list.is_empty() {
                let _ = writeln!(out, "\n{title}:");
                for l in list {
                    let _ = writeln!(out, "  {l}");
                }
            }
        }
        out
    }
}
