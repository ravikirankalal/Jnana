//! What is drawn of a block's lines: a long value cut (the rule of
//! `jnana_db::console::drawn_value`) with its column padded to what is drawn,
//! and each line's width, made once for a block.
//!
//! Not here: the lines themselves, which keep every character for Copy,
//! export, find, the agent and the saved file (`block.rs`), and drawing them
//! (`tab/view.rs`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use jnana_db::console::{DRAWN_CHARS, DRAWN_LINES, display_width, drawn_value};

use crate::block::{Line, Look, Span, SpanKind};

/// The most drawn of a line that does not say where its values are (CSV, a
/// message, a block saved before results kept their parts).
const PLAIN_CHARS: usize = 4_000;

/// A block's lines as they are drawn.
#[derive(Default)]
pub(crate) struct Drawn {
    /// The lines drawn otherwise than they are; `None`: not drawn (a value's
    /// lines past the most drawn).
    changed: HashMap<usize, Option<Line>>,
    /// Each line's drawn width in cells.
    widths: Vec<usize>,
    /// Something is not drawn whole.
    pub cut: bool,
}

impl Drawn {
    /// Line `ix` (`whole`) as drawn.
    pub fn line<'a>(&'a self, ix: usize, whole: &'a Line) -> Option<&'a Line> {
        match self.changed.get(&ix) {
            Some(changed) => changed.as_ref(),
            None => Some(whole),
        }
    }

    /// The drawn width of line `ix`.
    pub fn width(&self, ix: usize) -> usize {
        self.widths.get(ix).copied().unwrap_or(0)
    }

    fn of(lines: &[Line]) -> Self {
        let columns = long_columns(lines);
        let mut drawn = Drawn { widths: Vec::with_capacity(lines.len()), ..Drawn::default() };
        // Which line of a value that takes several this one is.
        let (mut of_value, mut continued, mut table_row_open) = (0, false, false);
        for (ix, line) in lines.iter().enumerate() {
            of_value = if continued { of_value + 1 } else { 0 };
            // psql marks a value that goes on; the mysql client only leaves
            // its row's closing bar for a later line.
            table_row_open = (table_row_open || line.text.starts_with("| ")) && !line.text.ends_with('|') && !line.spans.is_empty();
            continued = table_row_open || goes_on(line);
            if of_value >= DRAWN_LINES {
                drawn.changed.insert(ix, None);
                drawn.widths.push(0);
                drawn.cut = true;
                continue;
            }
            let mut new = redraw(line, &columns, &mut drawn.cut);
            if of_value == DRAWN_LINES - 1 && continued {
                new.get_or_insert_with(|| line.clone()).text.push('…');
                drawn.cut = true;
            }
            drawn.widths.push(display_width(&new.as_ref().unwrap_or(line).text));
            if let Some(new) = new {
                drawn.changed.insert(ix, Some(new));
            }
        }
        drawn
    }
}

/// Each block's drawn lines, made again when its lines change.
#[derive(Default)]
pub(crate) struct DrawnCache(RefCell<HashMap<u64, (Key, Rc<Drawn>)>>);

/// What says a block's lines are the ones last looked at: where they are, how
/// many, and where the last one's text is.
type Key = (usize, usize, usize);

impl DrawnCache {
    pub fn of(&self, block: u64, lines: &[Line]) -> Rc<Drawn> {
        let key = (lines.as_ptr() as usize, lines.len(), lines.last().map_or(0, |l| l.text.as_ptr() as usize));
        let mut held = self.0.borrow_mut();
        if let Some((_, drawn)) = held.get(&block).filter(|(k, _)| *k == key) {
            return drawn.clone();
        }
        let drawn = Rc::new(Drawn::of(lines));
        held.insert(block, (key, drawn.clone()));
        drawn
    }
}

fn is_value(kind: SpanKind) -> bool {
    !matches!(kind, SpanKind::Rule | SpanKind::Header)
}

fn goes_on(line: &Line) -> bool {
    line.look == Look::Plain && line.spans.iter().any(|s| s.kind == SpanKind::Rule && matches!(line.text.get(s.range.clone()), Some("+" | "↵")))
}

/// A column holding a long value: the cells it takes, and those it is drawn
/// in.
#[derive(Clone, Copy)]
struct Column {
    from: usize,
    to: usize,
    drawn: usize,
}

/// The columns of an aligned result that hold a value too long to draw. None
/// for unaligned and CSV output, which pads nothing.
fn long_columns(lines: &[Line]) -> Vec<Column> {
    let unaligned = lines.iter().any(|l| {
        l.spans.windows(2).any(|w| {
            is_value(w[0].kind) && w[1].kind == SpanKind::Rule && w[0].range.end == w[1].range.start && !matches!(l.text.get(w[1].range.clone()), Some("+" | "↵"))
        })
    });
    if unaligned {
        return Vec::new();
    }
    let mut found: Vec<Column> = Vec::new();
    for line in lines {
        for span in line.spans.iter().filter(|s| is_value(s.kind) && s.range.len() > DRAWN_CHARS) {
            let (Some(before), Some(value)) = (line.text.get(..span.range.start), line.text.get(span.range.clone())) else { continue };
            if value.chars().nth(DRAWN_CHARS).is_none() {
                continue;
            }
            let from = display_width(before);
            found.push(Column { from, to: from + display_width(value), drawn: display_width(&drawn_value(value)) });
        }
    }
    found.sort_by_key(|c| c.from);
    let mut columns: Vec<Column> = Vec::new();
    for c in found {
        match columns.last_mut().filter(|last| c.from < last.to) {
            Some(last) => {
                last.to = last.to.max(c.to);
                last.drawn = last.drawn.max(c.drawn);
            }
            None => columns.push(c),
        }
    }
    columns
}

/// The byte of `text` at cell `at`, or its end.
fn byte_at(text: &str, at: usize) -> usize {
    let mut cells = 0;
    let mut buf = [0; 4];
    for (ix, c) in text.char_indices() {
        if cells >= at {
            return ix;
        }
        cells += display_width(c.encode_utf8(&mut buf));
    }
    text.len()
}

/// A line being written again.
struct Out {
    text: String,
    spans: Vec<Span>,
}

impl Out {
    fn put(&mut self, piece: &str, kind: Option<SpanKind>) {
        let start = self.text.len();
        self.text.push_str(piece);
        if let Some(kind) = kind.filter(|_| !piece.is_empty()) {
            self.spans.push(Span { range: start..self.text.len(), kind });
        }
    }

    fn pad(&mut self, cells: usize) {
        self.text.extend(std::iter::repeat_n(' ', cells));
    }

    /// `line`'s bytes `at`, its values cut.
    fn copy(&mut self, line: &Line, at: Range<usize>, cut: &mut bool) {
        let mut done = at.start;
        for span in line.spans.iter().filter(|s| s.range.start < at.end && s.range.end > at.start) {
            let (from, to) = (span.range.start.max(done), span.range.end.min(at.end));
            let (Some(gap), Some(piece)) = (line.text.get(done..from), line.text.get(from..to)) else { continue };
            self.put(gap, None);
            if is_value(span.kind) {
                let shown = drawn_value(piece);
                *cut |= shown.ends_with('…') && !piece.ends_with('…');
                self.put(&shown, Some(span.kind));
            } else {
                self.put(piece, Some(span.kind));
            }
            done = to;
        }
        self.put(line.text.get(done..at.end).unwrap_or_default(), None);
    }
}

/// `line` as drawn, when that is not as it is.
fn redraw(line: &Line, columns: &[Column], cut: &mut bool) -> Option<Line> {
    if line.spans.is_empty() {
        if line.text.len() <= PLAIN_CHARS {
            return None;
        }
        let (at, _) = line.text.char_indices().nth(PLAIN_CHARS)?;
        *cut = true;
        return Some(Line { text: format!("{}…", &line.text[..at]), ..line.clone() });
    }
    let long_value = |s: &Span| {
        is_value(s.kind) && line.text.get(s.range.clone()).is_some_and(|v| v.contains('\t') || (v.len() > DRAWN_CHARS && v.chars().nth(DRAWN_CHARS).is_some()))
    };
    // A line ending before the first long column has nothing to change there.
    let in_a_column = columns.first().is_some_and(|c| byte_at(&line.text, c.from) < line.text.len());
    if !in_a_column && !line.spans.iter().any(long_value) {
        return None;
    }
    let mut out = Out { text: String::new(), spans: Vec::new() };
    let mut done = 0;
    for column in columns {
        let from = byte_at(&line.text, column.from).max(done);
        let to = byte_at(&line.text, column.to).max(from);
        out.copy(line, done..from, cut);
        done = to;
        let content = line.spans.iter().find(|s| s.kind != SpanKind::Rule && s.range.start >= from && s.range.start < to);
        match content {
            // A value or a heading: padded again to the drawn width.
            Some(span) => {
                let (Some(lead), Some(piece)) = (line.text.get(from..span.range.start), line.text.get(span.range.clone())) else { continue };
                let shown = if span.kind == SpanKind::Header { piece.into() } else { drawn_value(piece) };
                *cut |= shown.ends_with('…') && !piece.ends_with('…');
                let spare = column.drawn.saturating_sub(display_width(&shown));
                let before = if span.kind == SpanKind::Header { spare / 2 } else { display_width(lead).min(spare) };
                out.pad(before);
                out.put(&shown, Some(span.kind));
                out.pad(spare - before);
            }
            // A rule, or an empty cell: as long as the drawn width.
            None => {
                let end = from + byte_at(line.text.get(from..to).unwrap_or_default(), column.drawn);
                out.copy(line, from..end, cut);
            }
        }
    }
    out.copy(line, done..line.text.len(), cut);
    // As the client prints it: nothing after the last character.
    let end = out.text.trim_end().len();
    out.text.truncate(end);
    out.spans.retain_mut(|s| {
        s.range.end = s.range.end.min(end);
        s.range.start < s.range.end
    });
    Some(Line { text: out.text, spans: out.spans, ..line.clone() })
}
