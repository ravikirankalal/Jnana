//! What a block draws of its lines: a result with a value too long to draw
//! as the client printed it with the value cut ([`Drawn`], made with the
//! result), any other line too long to draw cut at [`PLAIN_CHARS`], and the
//! width of what is shown. No table text is read back and no row is left out.
//!
//! Not here: printing the cut form (`jnana_db::console`), taking a result
//! into its block (`tab/outcome.rs`), drawing the lines (`tab/view.rs`).

use std::borrow::Cow;
use std::cell::Cell;

use serde::{Deserialize, Serialize};

use super::{Block, Line, Span, SpanKind};

/// The most drawn of a line no cut form stands for (a message, CSV, the
/// lines of a block saved before results kept their cut form).
const PLAIN_CHARS: usize = 4_000;

/// What a block draws in place of the line that holds this and the `whole - 1`
/// after it: the same result with its long values cut.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Drawn {
    pub whole: usize,
    pub lines: Vec<Line>,
    /// The first of `lines` that holds a cut value.
    #[serde(default)]
    pub first_cut: usize,
}

/// The lines a block shows.
pub struct Shown<'a> {
    pub lines: Vec<Cow<'a, Line>>,
    /// How many there are to show in all.
    pub total: usize,
    /// One of `lines` is not drawn whole.
    pub cut: bool,
}

/// The lines shown and their widest, until either changes.
type Measured = ((usize, usize, usize, usize), usize);

/// The widest of the lines last shown, kept with the block so that no frame
/// measures them again. Not part of what the block is.
#[derive(Debug, Clone, Default)]
pub struct Widest(Cell<Option<Measured>>);

impl PartialEq for Widest {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Block {
    /// The first `take` lines as drawn, and how many there are in all.
    pub fn shown_lines(&self, take: usize) -> Shown<'_> {
        let mut shown = Shown { lines: Vec::new(), total: 0, cut: false };
        let mut ix = 0;
        while let Some(line) = self.lines.get(ix) {
            let room = take.saturating_sub(shown.lines.len());
            match &line.drawn {
                Some(drawn) => {
                    shown.lines.extend(drawn.lines.iter().take(room).map(Cow::Borrowed));
                    shown.cut |= drawn.first_cut < room.min(drawn.lines.len());
                    shown.total += drawn.lines.len();
                    ix += drawn.whole.max(1);
                }
                None => {
                    if room > 0 {
                        let (line, cut) = self.cut_line(line);
                        shown.cut |= cut;
                        shown.lines.push(with_tabs_swapped(line));
                    }
                    shown.total += 1;
                    ix += 1;
                }
            }
        }
        shown
    }

    /// How many lines there are to show.
    pub fn drawn_len(&self) -> usize {
        self.shown_lines(0).total
    }

    /// A line's values say where its width comes from: in a block whose
    /// results came with their cut form it is drawn as it is. Whether it was
    /// cut.
    fn cut_line<'a>(&self, line: &'a Line) -> (Cow<'a, Line>, bool) {
        if (self.drawn_forms && !line.spans.is_empty()) || line.text.len() <= PLAIN_CHARS {
            return (Cow::Borrowed(line), false);
        }
        let Some((at, _)) = line.text.char_indices().nth(PLAIN_CHARS) else { return (Cow::Borrowed(line), false) };
        let spans = line.spans.iter().filter(|s| s.range.start < at).map(|s| Span { range: s.range.start..s.range.end.min(at), kind: s.kind }).collect();
        let cut = Line {
            kind: line.kind,
            text: format!("{}…", &line.text[..at]),
            link: line.link.clone(),
            look: line.look.clone(),
            spans,
            shown_only: line.shown_only,
            drawn: None,
            row: line.row,
        };
        (Cow::Owned(cut), true)
    }

    /// The most characters a line of `shown` (this block's) holds.
    pub(crate) fn widest(&self, shown: &[Cow<'_, Line>]) -> usize {
        let last = self.lines.last().map_or(0, |l| l.text.as_ptr() as usize);
        let key = (self.lines.as_ptr() as usize, self.lines.len(), last, shown.len());
        if let Some((_, widest)) = self.widest_seen.0.get().filter(|(k, _)| *k == key) {
            return widest;
        }
        let widest = shown.iter().map(|l| l.text.chars().count()).max().unwrap_or(0);
        self.widest_seen.0.set(Some((key, widest)));
        widest
    }
}

/// `line` with each tab of a value drawn as "→", one column wide, as the
/// client counted it in the widths around it.
fn with_tabs_swapped(line: Cow<'_, Line>) -> Cow<'_, Line> {
    let in_a_value = |s: &Span| !matches!(s.kind, SpanKind::Rule | SpanKind::Header) && line.text.get(s.range.clone()).is_some_and(|v| v.contains('\t'));
    if !line.text.contains('\t') || !line.spans.iter().any(in_a_value) {
        return line;
    }
    let mut swapped = line.into_owned();
    let (mut text, mut done) = (String::new(), 0);
    for span in &mut swapped.spans {
        let (Some(gap), Some(piece)) = (swapped.text.get(done..span.range.start), swapped.text.get(span.range.clone())) else { continue };
        done = span.range.end;
        text.push_str(gap);
        let start = text.len();
        match span.kind {
            SpanKind::Rule | SpanKind::Header => text.push_str(piece),
            _ => text.push_str(&piece.replace('\t', "→")),
        }
        span.range = start..text.len();
    }
    text.push_str(swapped.text.get(done..).unwrap_or_default());
    swapped.text = text;
    Cow::Owned(swapped)
}
