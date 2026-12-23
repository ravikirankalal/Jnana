//! SQL in the editor's colours for rows that list queries ([`crate::QueryRow`]).
//!
//! The SQL is highlighted as written (several lines and all) with one shared
//! highlighter and the theme's `highlight_theme`; only then is it collapsed
//! onto one line for the row, its colour ranges moved with it. Highlighting
//! the collapsed line instead would turn everything after a leading
//! `-- comment` into comment.
//!
//! Results are kept per thread, by text, for the highlight theme they were
//! made for, so a list re-rendering every frame highlights each query once.
//!
//! Building a highlighter compiles the grammar's query (tens of
//! milliseconds), so one is kept and given each new text ([`reparse`]); an
//! SQL editor whose text Jnana sets keeps its own ([`kept_highlighter`]).
//!
//! Not here: what a surface lays over these colours (the Terminal's
//! statements in `jnana-terminal`, the palette's matches in `jnana-app`).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::component::Theme;
use gpui_kit::component::highlighter::SyntaxHighlighter;
use gpui_kit::component::input::{
    EditorState, FoldRange, HighlightStyleResolver, InputEdit, InputHighlighter, InputHighlighterFactory, Rope, RopeExt as _,
};
use gpui_kit::{Context, FontWeight, HighlightStyle, Hsla, SharedString, UnderlineStyle, Window, px};

/// Styled byte ranges, sorted and not overlapping (as `StyledText` wants).
pub type Styles = Vec<(Range<usize>, HighlightStyle)>;

/// The longest compacted line kept: a row shows far less.
const LINE_MAX: usize = 2_000;
/// The longest text highlighted as written; past it only the compacted line is.
const FULL_MAX: usize = 20_000;
/// Entries kept before the cache starts over.
const CACHE_MAX: usize = 4_000;

/// One query's highlights.
#[derive(Debug)]
pub struct SqlHl {
    /// The query on one line, words joined by single spaces ([`compact`]).
    pub line: String,
    pub line_styles: Styles,
    /// The query as written, with its styles (for the selected row).
    pub full_styles: Styles,
}

/// `sql` on one line: words joined by single spaces, cut after about 2,000
/// bytes. Match ranges given to [`crate::QueryRow::sql_matches`] are byte
/// ranges in this text.
pub fn compact(sql: &str) -> String {
    collapse::<()>(sql, &[]).0
}

thread_local! {
    static HIGHLIGHTER: RefCell<Option<SyntaxHighlighter>> = const { RefCell::new(None) };
    static CACHE: RefCell<(usize, HashMap<Arc<str>, Rc<SqlHl>>)> = RefCell::default();
}

fn theme_id(theme: &Theme) -> usize {
    Arc::as_ptr(&theme.highlight_theme) as *const () as usize
}

/// `sql`'s highlights for `theme`, made once and kept.
pub fn highlights(sql: &str, theme: &Theme) -> Rc<SqlHl> {
    let id = theme_id(theme);
    if let Some(hit) = CACHE.with(|c| {
        let c = c.borrow();
        (c.0 == id).then(|| c.1.get(sql).cloned()).flatten()
    }) {
        return hit;
    }
    let full = if sql.len() <= FULL_MAX { highlight_with(sql, &*theme.highlight_theme) } else { Vec::new() };
    let (line, line_styles) = collapse(sql, &full);
    let hl = Rc::new(SqlHl { line, line_styles: normalize(line_styles), full_styles: normalize(full) });
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if c.0 != id || c.1.len() >= CACHE_MAX {
            *c = (id, HashMap::new());
        }
        c.1.insert(Arc::from(sql), hl.clone());
    });
    hl
}

/// `sql` styled by `resolver`, with the shared highlighter (made on first
/// use).
pub fn highlight_with(sql: &str, resolver: &dyn HighlightStyleResolver) -> Styles {
    let began = Instant::now();
    let rope = Rope::from(sql);
    let styles = HIGHLIGHTER.with(|cell| {
        let mut cell = cell.borrow_mut();
        let highlighter = cell.get_or_insert_with(build);
        reparse(highlighter, &rope);
        highlighter
            .styles(&(0..sql.len()), resolver)
            .into_iter()
            .filter(|(r, _)| r.start < r.end && r.end <= sql.len())
            .collect()
    });
    SPENT.with(|s| s.set(s.get() + began.elapsed()));
    styles
}

thread_local! {
    static BUILT: Cell<usize> = const { Cell::new(0) };
    static SPENT: Cell<Duration> = const { Cell::new(Duration::ZERO) };
}

/// On this thread so far: the highlighters built here and the time spent in
/// [`highlight_with`] (for tests and timings).
pub fn counters() -> (usize, Duration) {
    (BUILT.with(Cell::get), SPENT.with(Cell::get))
}

fn build() -> SyntaxHighlighter {
    BUILT.with(|b| b.set(b.get() + 1));
    SyntaxHighlighter::new("sql")
}

/// Parses `text` in `highlighter`, in place of whatever it last held. The
/// edit says so: `update(None, ..)` reads the new text as inserted before
/// the old one, and the old tree's nodes can then end up past the new text.
pub fn reparse(highlighter: &mut SyntaxHighlighter, text: &Rope) {
    let end = |rope: &Rope| {
        let at = rope.offset_to_point(rope.len());
        tree_sitter::Point::new(at.row, at.column)
    };
    let old = highlighter.text();
    let edit = tree_sitter::InputEdit {
        start_byte: 0,
        old_end_byte: old.len(),
        new_end_byte: text.len(),
        start_position: tree_sitter::Point::new(0, 0),
        old_end_position: end(old),
        new_end_position: end(text),
    };
    highlighter.update(Some(edit), text, None);
}

/// For an SQL editor whose text Jnana sets (`set_value`): the kit then drops
/// the editor's highlighter and asks for a new one, and this hands the same
/// one back. No folding, and every change is parsed whole, which suits a
/// prompt.
pub fn kept_highlighter() -> InputHighlighterFactory {
    let kept: RefCell<Option<Rc<RefCell<SyntaxHighlighter>>>> = RefCell::default();
    Rc::new(move |_| {
        let one = kept.borrow_mut().get_or_insert_with(|| Rc::new(RefCell::new(build()))).clone();
        Some(Box::new(Kept(one)) as Box<dyn InputHighlighter>)
    })
}

struct Kept(Rc<RefCell<SyntaxHighlighter>>);

impl InputHighlighter for Kept {
    fn language(&self) -> SharedString {
        self.0.borrow().language().clone()
    }

    fn update(&mut self, _: Option<InputEdit>, text: &Rope, _: bool, _: &mut Window, _: &mut Context<EditorState>) {
        reparse(&mut self.0.borrow_mut(), text);
    }

    fn styles(&self, range: &Range<usize>, resolver: &dyn HighlightStyleResolver) -> Vec<(Range<usize>, HighlightStyle)> {
        self.0.borrow().styles(range, resolver)
    }

    fn fold_ranges(&self, _: &Rope) -> Vec<FoldRange> {
        Vec::new()
    }
}

/// Sorted, overlaps cut away (the earlier range wins).
fn normalize(mut styles: Styles) -> Styles {
    styles.sort_by_key(|(r, _)| (r.start, r.end));
    let mut out: Styles = Vec::with_capacity(styles.len());
    let mut at = 0;
    for (r, s) in styles {
        let start = r.start.max(at);
        if start < r.end {
            out.push((start..r.end, s));
            at = r.end;
        }
    }
    out
}

/// `sql` on one line with `spans` moved onto it.
pub fn collapse<T: Clone>(sql: &str, spans: &[(Range<usize>, T)]) -> (String, Vec<(Range<usize>, T)>) {
    let mut out = String::with_capacity(sql.len().min(LINE_MAX));
    let mut words: Vec<(Range<usize>, usize)> = Vec::new();
    for word in sql.split_whitespace() {
        if out.len() > LINE_MAX {
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        let start = word.as_ptr() as usize - sql.as_ptr() as usize;
        words.push((start..start + word.len(), out.len()));
        out.push_str(word);
    }
    let map = |pos: usize| -> usize {
        let k = words.partition_point(|(r, _)| r.end <= pos);
        match words.get(k) {
            None => out.len(),
            Some((r, at)) if pos >= r.start => at + (pos - r.start),
            Some((_, at)) => match k.checked_sub(1).map(|j| &words[j]) {
                Some((prev, prev_at)) if prev.end == pos => prev_at + prev.len(),
                _ => *at,
            },
        }
    };
    let moved = spans
        .iter()
        .filter_map(|(r, t)| {
            let (start, end) = (map(r.start), map(r.end));
            (start < end).then(|| (start..end, t.clone()))
        })
        .collect();
    (out, moved)
}

/// The styles within `line` (a byte range of the text), relative to its start.
pub fn slice(styles: &[(Range<usize>, HighlightStyle)], line: Range<usize>) -> Styles {
    styles
        .iter()
        .filter_map(|(r, s)| {
            let (start, end) = (r.start.max(line.start), r.end.min(line.end));
            (start < end).then(|| (start - line.start..end - line.start, *s))
        })
        .collect()
}

/// `base` with the `matches` ranges emphasised (weight 600 and a hairline
/// underline in the token's colour, `plain` where it has none), over a text
/// of `len` bytes. Sorted and not overlapping.
pub fn emphasize(base: &[(Range<usize>, HighlightStyle)], matches: &[Range<usize>], len: usize, plain: Hsla) -> Styles {
    emphasize_with(base, matches, len, |s| matched(s, plain))
}

/// [`emphasize`] with the matched pieces' style made by `mark` from the
/// style under them.
pub fn emphasize_with(
    base: &[(Range<usize>, HighlightStyle)],
    matches: &[Range<usize>],
    len: usize,
    mark: impl Fn(HighlightStyle) -> HighlightStyle,
) -> Styles {
    if matches.is_empty() {
        return base.to_vec();
    }
    let mut full: Styles = Vec::new();
    let mut at = 0;
    for (r, s) in base {
        let r = r.start.max(at)..r.end.min(len);
        if r.is_empty() {
            continue;
        }
        if r.start > at {
            full.push((at..r.start, HighlightStyle::default()));
        }
        at = r.end;
        full.push((r, *s));
    }
    if at < len {
        full.push((at..len, HighlightStyle::default()));
    }
    let mut out = Vec::new();
    for (r, s) in full {
        let mut cuts = vec![r.start, r.end];
        for m in matches {
            for p in [m.start, m.end] {
                if p > r.start && p < r.end {
                    cuts.push(p);
                }
            }
        }
        cuts.sort_unstable();
        cuts.dedup();
        for w in cuts.windows(2) {
            let piece = w[0]..w[1];
            let hit = matches.iter().any(|m| m.start <= piece.start && piece.end <= m.end);
            out.push((piece, if hit { mark(s) } else { s }));
        }
    }
    out.retain(|(_, s)| *s != HighlightStyle::default());
    out
}

fn matched(style: HighlightStyle, plain: Hsla) -> HighlightStyle {
    let color = style.color.unwrap_or(plain);
    HighlightStyle {
        font_weight: Some(FontWeight::SEMIBOLD),
        // A hairline, as drawn.
        underline: Some(UnderlineStyle { thickness: px(1.), color: Some(color), wavy: false }),
        ..style
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_joins_words_with_one_space() {
        assert_eq!(compact("select *\n  from   orders\n"), "select * from orders");
        assert_eq!(compact(""), "");
    }

    #[test]
    fn collapse_moves_spans_onto_the_line() {
        let sql = "select\n   1";
        let (line, spans) = collapse(sql, &[(0..6, 'k'), (10..11, 'n')]);
        assert_eq!(line, "select 1");
        assert_eq!(spans, vec![(0..6, 'k'), (7..8, 'n')]);
    }

    #[test]
    fn normalize_sorts_and_cuts_overlaps() {
        let s = HighlightStyle::default();
        let out = normalize(vec![(4..8, s), (0..5, s), (6..7, s)]);
        let ranges: Vec<_> = out.into_iter().map(|(r, _)| r).collect();
        assert_eq!(ranges, vec![0..5, 5..8]);
    }

    #[test]
    fn emphasize_styles_matches_on_plain_text() {
        let out = emphasize(&[], &[2..4], 6, Hsla::default());
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].0, 2..4);
        assert_eq!(out[0].1.font_weight, Some(FontWeight::SEMIBOLD));
    }

    /// Statement after statement, longer and shorter, over several lines:
    /// one highlighter, and each coloured as a new one would colour it.
    #[test]
    fn different_statements_share_one_highlighter() {
        let theme = gpui_kit::component::highlighter::HighlightTheme::default_dark();
        let built = counters().0;
        for sql in ["SELECT 1;", "select id, name\nfrom orders\nwhere id > 1;", "update t set a = 'x';", "-- note\nSELECT 2;", "SELECT 1;"] {
            let styles = highlight_with(sql, &*theme);
            let mut fresh = SyntaxHighlighter::new("sql");
            fresh.update(None, &Rope::from(sql), None);
            let expected: Styles = fresh.styles(&(0..sql.len()), &*theme).into_iter().filter(|(r, _)| r.start < r.end && r.end <= sql.len()).collect();
            assert_eq!(styles, expected, "{sql}");
        }
        assert_eq!(counters().0, built + 1);
    }

    #[test]
    fn slice_is_relative_to_the_line() {
        let s = HighlightStyle::default();
        let out = slice(&[(0..3, s), (5..9, s)], 4..8);
        assert_eq!(out.into_iter().map(|(r, _)| r).collect::<Vec<_>>(), vec![1..4]);
    }
}
