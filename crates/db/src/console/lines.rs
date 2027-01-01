//! A formatted result line by line, with what each part of a line is, so
//! the terminal can colour values by type ([`super::Console::format_lines`]).
//! The lines' text joined with `\n` is exactly [`super::Console::format`].

use std::borrow::Cow;
use std::ops::Range;

use crate::ValueKind;

/// The most of one value a block draws, in characters and in lines.
pub const DRAWN_CHARS: usize = 500;
pub const DRAWN_LINES: usize = 5;

/// `value` as a Terminal block and a tab's Activity draw it: cut to
/// [`DRAWN_CHARS`] and [`DRAWN_LINES`] with "…", and a tab as "→", one column
/// wide, as the client counted it; whether it was cut. The value itself is
/// what is kept and exported, and what CSV copies (TSV blanks its breaks).
pub fn drawn_value(value: &str) -> (Cow<'_, str>, bool) {
    let (shown, cut) = cut_value(value, '…');
    let shown = if shown.contains('\t') { Cow::Owned(shown.replace('\t', "→")) } else { shown };
    (shown, cut)
}

/// `value` cut as [`drawn_value`] cuts it, ending in `mark`; whether it was.
pub(super) fn cut_value(value: &str, mark: char) -> (Cow<'_, str>, bool) {
    let long = value.char_indices().nth(DRAWN_CHARS).map(|(at, _)| at);
    let tall = value.match_indices('\n').nth(DRAWN_LINES - 1).map(|(at, _)| at);
    match long.into_iter().chain(tall).min() {
        Some(at) => (Cow::Owned(format!("{}{mark}", &value[..at])), true),
        None => (Cow::Borrowed(value), false),
    }
}

/// One line of a formatted result, with what each part of it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormattedLine {
    pub text: String,
    pub role: LineRole,
    /// Byte ranges into `text`, sorted, not overlapping. Text not covered
    /// is plain (spaces, padding).
    pub spans: Vec<CellSpan>,
    /// The result row (0-based, in result order) this line prints, whole or
    /// in part; `None` for headings, rules, footers and CSV.
    pub row: Option<usize>,
}

/// A part of a [`FormattedLine`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CellSpan {
    pub range: Range<usize>,
    pub kind: CellKind,
}

/// What a line of a result is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LineRole {
    /// Column headings (psql, mysql, SQL*Plus).
    Header,
    /// psql's `---+---` under the headings; `\x`'s `-[ RECORD 1 ]----`
    /// (mysql `\G`: its `*** 1. row ***` line).
    HeaderRule,
    /// mysql's `+---+---+`, SQL*Plus's `-------- ----` dash rows, psql's
    /// outer rules with `\pset border 2`.
    Border,
    /// A data row (also an expanded-mode `name | value` line).
    Row,
    /// `(3 rows)`, `3 rows in set (0.001 sec)`, `3 rows selected.`,
    /// `Time: …`, `Query OK, …`.
    Footer,
    /// Anything else: command tags, errors, notes, a title, `Ran as: …`.
    Other,
}

/// What a span of a line is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CellKind {
    /// A heading's text (expanded mode: the field name).
    Header,
    /// Separators inside a line (`|`, `:`, `,`), rule characters, psql's
    /// line-continuation mark.
    Rule,
    /// The NULL display text (`\pset null`, `SET NULL`, mysql `NULL`).
    Null,
    /// A non-NULL cell, by its column's kind (MariaDB `tinyint(1)` /
    /// `BOOLEAN` columns are [`ValueKind::Bool`]).
    Value(ValueKind),
}

impl FormattedLine {
    pub(crate) fn new(role: LineRole) -> Self {
        Self { text: String::new(), role, spans: Vec::new(), row: None }
    }

    /// A line with no spans.
    pub(crate) fn plain(role: LineRole, text: impl Into<String>) -> Self {
        Self { text: text.into(), role, spans: Vec::new(), row: None }
    }

    /// Of row `row` of the result.
    pub(crate) fn of_row(mut self, row: usize) -> Self {
        self.row = Some(row);
        self
    }

    /// A rule line: every run of non-space characters is a [`CellKind::Rule`].
    pub(crate) fn rule(role: LineRole, text: &str) -> Self {
        let mut l = Self::new(role);
        let mut run = String::new();
        for c in text.chars() {
            if c == ' ' {
                l.span(&std::mem::take(&mut run), CellKind::Rule);
                l.text.push(' ');
            } else {
                run.push(c);
            }
        }
        l.span(&run, CellKind::Rule);
        l
    }

    /// Plain text.
    pub(crate) fn push(&mut self, s: &str) {
        self.text.push_str(s);
    }

    /// `s` as one span (none when `s` is empty).
    pub(crate) fn span(&mut self, s: &str, kind: CellKind) {
        let start = self.text.len();
        self.text.push_str(s);
        if !s.is_empty() {
            self.spans.push(CellSpan { range: start..self.text.len(), kind });
        }
    }

    /// `s` padded to `width` columns, `left` of them before it: the span
    /// covers `s` only.
    pub(crate) fn padded(&mut self, s: &str, left: usize, width: usize, kind: Option<CellKind>) {
        self.text.extend(std::iter::repeat_n(' ', left));
        match kind {
            Some(k) => self.span(s, k),
            None => self.push(s),
        }
        let used = left + super::scan::width(s);
        self.text.extend(std::iter::repeat_n(' ', width.saturating_sub(used)));
    }

    /// `s` in a column of `width`, right-aligned or not.
    pub(crate) fn cell(&mut self, s: &str, width: usize, right: bool, kind: Option<CellKind>) {
        let left = if right { width.saturating_sub(super::scan::width(s)) } else { 0 };
        self.padded(s, left, width, kind);
    }

    /// Without trailing whitespace; spans end where the text does.
    fn trim_end(&mut self) {
        let end = self.text.trim_end().len();
        self.text.truncate(end);
        self.spans.retain_mut(|s| {
            s.range.end = s.range.end.min(end);
            s.range.start < s.range.end
        });
    }

    /// Split at each `\n` in the text (a multi-line value), spans with it.
    fn split_newlines(self) -> Vec<FormattedLine> {
        if !self.text.contains('\n') {
            return vec![self];
        }
        let mut out = Vec::new();
        let mut start = 0;
        for piece in self.text.split('\n') {
            let end = start + piece.len();
            let spans = self
                .spans
                .iter()
                .filter_map(|s| {
                    let (a, b) = (s.range.start.max(start), s.range.end.min(end));
                    (a < b).then(|| CellSpan { range: a - start..b - start, kind: s.kind })
                })
                .collect();
            out.push(FormattedLine { text: piece.to_string(), role: self.role, spans, row: self.row });
            start = end + 1;
        }
        out
    }
}

/// Text that may hold several lines, each with `role` and no spans.
pub(crate) fn text_lines(text: &str, role: LineRole) -> Vec<FormattedLine> {
    text.split('\n').map(|l| FormattedLine::plain(role, l)).collect()
}

/// At least one line (an empty text is one empty line, as a string's
/// `"" + "\n" + more` reads).
pub(crate) fn some_line(mut lines: Vec<FormattedLine>) -> Vec<FormattedLine> {
    if lines.is_empty() {
        lines.push(FormattedLine::plain(LineRole::Other, ""));
    }
    lines
}

/// One line per physical line, without trailing whitespace, and no last
/// empty line after others (as `str::lines` reads a text ending in `\n`).
pub(crate) fn normalize(lines: Vec<FormattedLine>) -> Vec<FormattedLine> {
    let mut out: Vec<FormattedLine> = lines.into_iter().flat_map(FormattedLine::split_newlines).collect();
    if out.len() > 1 && out.last().is_some_and(|l| l.text.is_empty()) {
        out.pop();
    }
    for l in &mut out {
        l.trim_end();
    }
    out
}

/// The lines' text, joined with `\n`.
pub(crate) fn join(lines: &[FormattedLine]) -> String {
    lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n")
}
