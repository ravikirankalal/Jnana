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

use super::{Block, Line, Span};

/// The most drawn of a line no cut form stands for (a message, CSV, the
/// lines of a block saved before results kept their cut form).
const PLAIN_CHARS: usize = 4_000;

/// What a block draws in place of the line that holds this and the `whole - 1`
/// after it: the same result with its long values cut.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Drawn {
    pub whole: usize,
    pub lines: Vec<Line>,
    /// A value was cut (not only a tab drawn as "→").
    pub cut: bool,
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
                    shown.cut |= drawn.cut && room > 0;
                    shown.total += drawn.lines.len();
                    ix += drawn.whole.max(1);
                }
                None => {
                    if room > 0 {
                        let line = self.cut_line(line);
                        shown.cut |= matches!(line, Cow::Owned(_));
                        shown.lines.push(line);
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
    /// results came with their cut form it is drawn as it is.
    fn cut_line<'a>(&self, line: &'a Line) -> Cow<'a, Line> {
        if (self.drawn_forms && !line.spans.is_empty()) || line.text.len() <= PLAIN_CHARS {
            return Cow::Borrowed(line);
        }
        let Some((at, _)) = line.text.char_indices().nth(PLAIN_CHARS) else { return Cow::Borrowed(line) };
        let spans = line.spans.iter().filter(|s| s.range.start < at).map(|s| Span { range: s.range.start..s.range.end.min(at), kind: s.kind }).collect();
        Cow::Owned(Line {
            kind: line.kind,
            text: format!("{}…", &line.text[..at]),
            link: line.link.clone(),
            look: line.look.clone(),
            spans,
            shown_only: line.shown_only,
            drawn: None,
        })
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
