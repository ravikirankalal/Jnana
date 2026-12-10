//! Recent queries' SQL in the editor's colours (board 7.11 of the phase 7
//! canvas): the row's one line and the preview's lines.
//!
//! The SQL is highlighted as written, several lines and all, with the
//! editor's highlighter and `highlight_theme`; only then is it collapsed onto
//! one line for the row, its colour ranges moved with it. Highlighting the
//! collapsed line instead would turn everything after a leading `-- comment`
//! into comment.
//!
//! On the row, a search match keeps its token's colour and gains weight 600
//! and a 1px underline in that colour; a match past the row's end moves the
//! start of the shown line to a few words before it, after a muted "… ".
//!
//! The ranges are made once per query and theme, with one shared
//! highlighter, and kept here across palette openings; only the selection
//! and the match are laid over them per frame. The view makes at most a few
//! per frame (`view::HL_PER_FRAME`), top rows first.
//!
//! If the terminal or the editor want the same thing, this belongs in
//! `jnana_ui`.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::Theme;
use gpui_kit::component::highlighter::{LanguageRegistry, SyntaxHighlighter};
use gpui_kit::component::input::{HighlightStyleResolver, Rope};
use gpui_kit::{FontWeight, HighlightStyle, Hsla, SharedString, UnderlineStyle, px};
use jnana_db::QueryKey;

/// One coloured stretch of SQL: the editor's style, and whether it is a
/// comment (the selected row shows comments in the muted foreground).
#[derive(Clone, Debug, PartialEq)]
pub struct Tok {
    pub style: HighlightStyle,
    pub comment: bool,
}

pub type Spans<T> = Vec<(Range<usize>, T)>;

/// About what a recent query's row shows of its line before the ellipsis
/// (mono, 600px list beside the preview).
pub const ROW_CHARS: usize = 60;
/// How far before a late match the shown line starts.
const LEAD_CHARS: usize = 22;
/// What a moved line starts with.
pub const MORE: &str = "… ";
/// Preview lines at most; a statement is rarely longer.
pub const PREVIEW_LINES: usize = 400;

/// A recent query's SQL, highlighted once.
#[derive(Clone, Debug)]
pub struct QueryHl {
    /// The one line the row shows (the same text as `sources::one_line`).
    pub line: SharedString,
    pub line_toks: Spans<Tok>,
    pub lines: Vec<PreviewLine>,
}

/// One line of the preview.
#[derive(Clone, Debug, PartialEq)]
pub struct PreviewLine {
    pub text: SharedString,
    pub toks: Spans<Tok>,
    /// The "… 9 more lines" line.
    pub more: bool,
}

impl QueryHl {
    pub fn new(sql: &str, theme: &Theme) -> Self {
        let toks = highlight(sql, theme);
        let (line, line_toks) = collapse(sql, &toks);
        Self { line: line.into(), line_toks, lines: preview_lines(sql, &toks, PREVIEW_LINES) }
    }
}

/// Entries the cache keeps at most before it starts over.
const CACHE_MAX: usize = 2_000;

thread_local! {
    /// Recent queries' highlights by query, for the highlight theme at the
    /// address in `.0`: kept across palette openings, made again only when
    /// the theme changes (its `Arc` is replaced only then).
    static CACHE: RefCell<(usize, HashMap<QueryKey, Rc<QueryHl>>)> = RefCell::default();
}

pub fn theme_id(theme: &Theme) -> usize {
    Arc::as_ptr(&theme.highlight_theme) as *const () as usize
}

/// The query's highlights if they were made for this theme.
pub fn cached(key: &QueryKey, theme: &Theme) -> Option<Rc<QueryHl>> {
    let id = theme_id(theme);
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if c.0 != id {
            *c = (id, HashMap::new());
        }
        c.1.get(key).cloned()
    })
}

/// Highlights the query and keeps the result.
pub fn make(key: QueryKey, sql: &str, theme: &Theme) -> Rc<QueryHl> {
    let hl = Rc::new(QueryHl::new(sql, theme));
    let id = theme_id(theme);
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if c.0 != id || c.1.len() >= CACHE_MAX {
            *c = (id, HashMap::new());
        }
        c.1.insert(key, hl.clone());
    });
    hl
}

/// How many highlights one frame may still make, and whether a row or the
/// preview went without (so another frame is asked for).
#[derive(Debug, Default)]
pub struct Budget {
    left: Cell<usize>,
    pending: Cell<bool>,
}

impl Budget {
    /// A new frame with `per_frame` highlights to spend.
    pub fn start(&self, per_frame: usize) {
        self.left.set(per_frame);
        self.pending.set(false);
    }

    /// Whether one highlight may be made now: within the frame's budget or
    /// `force`d (the selected row, the preview), and never while the shared
    /// highlighter is not made (`ready`). Otherwise it is owed to a later
    /// frame.
    pub fn take(&self, force: bool, ready: bool) -> bool {
        let left = self.left.get();
        if !ready || (!force && left == 0) {
            self.pending.set(true);
            return false;
        }
        self.left.set(left.saturating_sub(1));
        true
    }

    /// Something went without this frame.
    pub fn pending(&self) -> bool {
        self.pending.get()
    }
}

/// Whether the shared highlighter is made for the SQL highlights registered
/// now (making it is the slow part).
pub fn ready() -> bool {
    let query = sql_query();
    HIGHLIGHTER.with(|h| h.borrow().as_ref().is_some_and(|s| s.query == query))
}

/// Makes the shared highlighter.
pub fn warm() {
    let query = sql_query();
    HIGHLIGHTER.with(|h| {
        shared(&mut h.borrow_mut(), query);
    });
}

/// `sql` in the editor's colours, every byte covered.
pub fn highlight(sql: &str, theme: &Theme) -> Spans<Tok> {
    highlight_with(sql, &*theme.highlight_theme)
}

thread_local! {
    /// One SQL highlighter for every recent query: making one compiles the
    /// grammar's whole highlight query (tens of ms), parsing a statement
    /// takes well under one.
    static HIGHLIGHTER: RefCell<Option<Shared>> = const { RefCell::new(None) };
}

/// The shared highlighter and the SQL highlights query it was made from.
struct Shared {
    query: SharedString,
    highlighter: SyntaxHighlighter,
}

/// The SQL highlights query registered now. `jnana_ui`'s theme init
/// re-registers the kit's SQL grammar with Jnana's own patterns first
/// (numbers, a column's qualifier plain, …); a highlighter compiles the
/// query it finds when it is made and keeps it.
fn sql_query() -> SharedString {
    LanguageRegistry::singleton().language("sql").map(|c| c.highlights).unwrap_or_default()
}

/// The shared highlighter, made again when the registered query is no
/// longer the one it was made from.
fn shared(cell: &mut Option<Shared>, query: SharedString) -> &mut SyntaxHighlighter {
    if cell.as_ref().is_none_or(|s| s.query != query) {
        *cell = Some(Shared { query, highlighter: SyntaxHighlighter::new("sql") });
    }
    &mut cell.as_mut().expect("made above").highlighter
}

/// `sql` styled by `resolver`, with the shared highlighter, as a highlighter
/// made now would style it.
///
/// The flake of 10 Dec (`c` in `c.country` Plum, `1` green): the shared
/// highlighter had been made before a test on another thread ran the theme
/// init that registers Jnana's SQL patterns, so it still used the kit's own
/// query while a new highlighter used Jnana's. In the app the init runs
/// before the palette, but the highlighter follows the registry either way:
/// it is made again when the registered query changes.
///
/// `update(None, ..)` on a highlighter that parsed other text reads the
/// change as the new text inserted before the old: the old tree's nodes all
/// move to after the new text, so nothing inside it is reused. Only at its
/// very end could an old node be taken over; that would make the tree longer
/// than the text, so such a tree is thrown away with its highlighter and the
/// text parsed by a new one.
pub fn highlight_with(sql: &str, resolver: &dyn HighlightStyleResolver) -> Spans<Tok> {
    let rope = Rope::from(sql);
    let query = sql_query();
    HIGHLIGHTER.with(|cell| {
        let mut cell = cell.borrow_mut();
        let highlighter = shared(&mut cell, query);
        highlighter.update(None, &rope, None);
        let stale = highlighter.tree().is_some_and(|t| t.root_node().end_byte() > sql.len());
        if stale {
            let mut fresh = SyntaxHighlighter::new("sql");
            fresh.update(None, &rope, None);
            *highlighter = fresh;
        }
        tokens(sql, highlighter.styles(&(0..sql.len()), resolver))
    })
}

/// The highlighter's styles, comments marked.
pub fn tokens(sql: &str, styles: Vec<(Range<usize>, HighlightStyle)>) -> Spans<Tok> {
    styles
        .into_iter()
        .filter(|(r, _)| r.start < r.end && r.end <= sql.len())
        .map(|(r, style)| {
            let comment = sql.get(r.clone()).is_some_and(is_comment);
            (r, Tok { style, comment })
        })
        .collect()
}

fn is_comment(text: &str) -> bool {
    let t = text.trim_start();
    t.starts_with("--") || t.starts_with("/*")
}

/// `sql` on one line, words joined by single spaces (as
/// `sources::one_line`), with `spans` moved onto it.
pub fn collapse<T: Clone>(sql: &str, spans: &[(Range<usize>, T)]) -> (String, Spans<T>) {
    let mut out = String::with_capacity(sql.len().min(2_000));
    // Each word's range in `sql` and where it starts in `out`.
    let mut words: Vec<(Range<usize>, usize)> = Vec::new();
    for word in sql.split_whitespace() {
        if out.len() > 2_000 {
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        let start = word.as_ptr() as usize - sql.as_ptr() as usize;
        words.push((start..start + word.len(), out.len()));
        out.push_str(word);
    }
    // A position in `sql` to one in `out`. In the whitespace between two
    // words: the end of the first word when right on it, else after the
    // joining space.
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

/// The byte ranges of the preview's lines: blank lines at the ends dropped,
/// each line's trailing blanks dropped (as `preview::sql_lines`).
fn line_ranges(sql: &str) -> Vec<Range<usize>> {
    let trimmed = sql.trim_matches(|c| c == '\n' || c == '\r');
    let base = trimmed.as_ptr() as usize - sql.as_ptr() as usize;
    let mut out = Vec::new();
    let mut at = base;
    for line in trimmed.split('\n') {
        let kept = line.trim_end();
        out.push(at..at + kept.len());
        at += line.len() + 1;
    }
    out
}

/// The spans within `line`, relative to its start.
fn slice<T: Clone>(spans: &[(Range<usize>, T)], line: Range<usize>) -> Spans<T> {
    spans
        .iter()
        .filter_map(|(r, t)| {
            let (start, end) = (r.start.max(line.start), r.end.min(line.end));
            (start < end).then(|| (start - line.start..end - line.start, t.clone()))
        })
        .collect()
}

/// The preview's lines, at most `cap` (the last one then says how many more).
pub fn preview_lines(sql: &str, spans: &[(Range<usize>, Tok)], cap: usize) -> Vec<PreviewLine> {
    let ranges = line_ranges(sql);
    let mut out: Vec<PreviewLine> = ranges
        .iter()
        .take(cap)
        .map(|r| PreviewLine { text: sql[r.clone()].to_string().into(), toks: slice(spans, r.clone()), more: false })
        .collect();
    if ranges.len() > cap {
        out.pop();
        out.push(PreviewLine {
            text: format!("… {} more lines", ranges.len() - cap + 1).into(),
            toks: Vec::new(),
            more: true,
        });
    }
    out
}

/// Whether a preview line is the "… 9 more lines" that `preview::sql_lines`
/// ends a long text with.
pub fn is_more_line(line: &str) -> bool {
    line.starts_with("… ") && line.ends_with(" more lines")
}

/// A tab's or file's preview lines (as `preview::sql_lines` gives them) in
/// the editor's colours; the "… N more lines" line stays plain (muted).
pub fn text_lines(lines: &[SharedString], theme: &Theme) -> Vec<PreviewLine> {
    text_lines_with(lines, &*theme.highlight_theme)
}

pub fn text_lines_with(lines: &[SharedString], resolver: &dyn HighlightStyleResolver) -> Vec<PreviewLine> {
    let more = lines.last().is_some_and(|l| is_more_line(l));
    let body = &lines[..lines.len() - usize::from(more)];
    let text = body.iter().map(|l| l.as_ref()).collect::<Vec<&str>>().join("\n");
    let toks = highlight_with(&text, resolver);
    let mut out = Vec::with_capacity(lines.len());
    let mut at = 0;
    for line in body {
        let range = at..at + line.len();
        out.push(PreviewLine { text: line.clone(), toks: slice(&toks, range), more: false });
        at += line.len() + 1;
    }
    if more {
        out.push(PreviewLine { text: lines[lines.len() - 1].clone(), toks: Vec::new(), more: true });
    }
    out
}

/// The tokens' styles on a row: comments in `muted` when the row is
/// selected (the editor's comment colour is too faint on the selection
/// fill), still italic.
pub fn resolve(toks: &[(Range<usize>, Tok)], selected: bool, muted: Hsla) -> Spans<HighlightStyle> {
    toks.iter()
        .map(|(r, t)| {
            let mut style = t.style;
            if selected && t.comment {
                style.color = Some(muted);
            }
            (r.clone(), style)
        })
        .collect()
}

/// A matched character's style: its token's colour kept, weight 600 and a
/// 1px underline in that colour (`plain` where the token has none).
pub fn matched(style: HighlightStyle, plain: Hsla) -> HighlightStyle {
    let color = style.color.unwrap_or(plain);
    HighlightStyle {
        font_weight: Some(FontWeight::SEMIBOLD),
        // A hairline, as drawn.
        underline: Some(UnderlineStyle { thickness: px(1.), color: Some(color), wavy: false }),
        ..style
    }
}

/// `base` over `0..len` (gaps as plain text) with the `matches` ranges
/// styled by `matched`: sorted and not overlapping, as `StyledText` wants.
pub fn emphasize(base: &[(Range<usize>, HighlightStyle)], matches: &[Range<usize>], len: usize, plain: Hsla) -> Spans<HighlightStyle> {
    // Fill the gaps so a match on unstyled text is styled too.
    let mut full: Spans<HighlightStyle> = Vec::new();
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
            out.push((piece, if hit { matched(s, plain) } else { s }));
        }
    }
    // Keep only what differs from plain text: fewer runs to shape.
    out.retain(|(_, s)| *s != HighlightStyle::default());
    out
}

/// Where the row's line starts (a byte offset) so that the match on chars
/// `hits` shows before the row's ellipsis: `None` when it already does.
/// The line then starts at a word about [`LEAD_CHARS`] before the match.
pub fn window_start(text: &str, hits: &[usize]) -> Option<usize> {
    let (&first, &last) = (hits.first()?, hits.last()?);
    // The ellipsis takes the last shown character.
    if last + 2 <= ROW_CHARS || first <= LEAD_CHARS {
        return None;
    }
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let target = first - LEAD_CHARS;
    // The start of the word holding `target`.
    let mut start = target;
    while start > 0 && chars[start - 1].1 != ' ' {
        start -= 1;
    }
    // One very long word: cut inside it rather than lose the lead.
    if start == 0 || first - start > 2 * LEAD_CHARS {
        start = target;
    }
    Some(chars.get(start)?.0)
}

/// `spans` from byte `start` of their text on, moved right by `by`.
pub fn shift(spans: &[(Range<usize>, HighlightStyle)], start: usize, by: usize) -> Spans<HighlightStyle> {
    spans
        .iter()
        .filter(|(r, _)| r.end > start)
        .map(|(r, s)| (r.start.max(start) - start + by..r.end - start + by, *s))
        .collect()
}

/// A recent query's row line: the text and its styles, given the matched
/// byte ranges of `hl.line`.
pub fn row_line(
    hl: &QueryHl,
    matches: &[Range<usize>],
    hits: &[usize],
    selected: bool,
    plain: Hsla,
    muted: Hsla,
) -> (SharedString, Spans<HighlightStyle>) {
    let base = resolve(&hl.line_toks, selected, muted);
    let styles = emphasize(&base, matches, hl.line.len(), plain);
    match window_start(&hl.line, hits) {
        None => (hl.line.clone(), styles),
        Some(start) => {
            let text = format!("{MORE}{}", &hl.line[start..]);
            let mut out = vec![(0..MORE.len(), HighlightStyle { color: Some(muted), ..Default::default() })];
            out.extend(shift(&styles, start, MORE.len()));
            (text.into(), out)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palette::sources;
    use jnana_db::fuzzy as matcher;
    use gpui_kit::component::highlighter::HighlightTheme;

    fn tok(color: f32, comment: bool) -> Tok {
        Tok { style: HighlightStyle { color: Some(gpui_kit::hsla(color, 0.5, 0.5, 1.)), ..Default::default() }, comment }
    }

    fn texts<'a, T: Clone>(line: &'a str, spans: &[(Range<usize>, T)]) -> Vec<(&'a str, T)> {
        spans.iter().map(|(r, t)| (&line[r.clone()], t.clone())).collect()
    }

    #[test]
    fn collapsing_moves_the_ranges_and_ends_a_comment_with_its_line() {
        let sql = "-- Revenue by country\nselect c.country,\n       sum(o.total)\n  from orders o;";
        // As the highlighter gives them: every byte covered, the comment
        // up to its line's end.
        let at = |s: &str| sql.find(s).unwrap();
        let spans = vec![
            (0..at("\n"), "com"),
            (at("\n")..at("select"), "ws"),
            (at("select")..at("select") + 6, "kw"),
            (at("select") + 6..at("sum"), "id"),
            (at("sum")..at("sum") + 3, "fn"),
            (at("sum") + 3..at("from"), "id"),
            (at("from")..at("from") + 4, "kw"),
            (at("from") + 4..sql.len(), "id"),
        ];
        let (line, moved) = collapse(sql, &spans);
        assert_eq!(line, sources::one_line(sql), "the row's text is the matched text");
        assert_eq!(line, "-- Revenue by country select c.country, sum(o.total) from orders o;");
        let t = texts(&line, &moved);
        assert_eq!(t[0], ("-- Revenue by country", "com"), "the comment ends where its line did");
        assert_eq!(t[1], (" ", "ws"));
        assert_eq!(t[2], ("select", "kw"), "the SQL after the comment is not comment");
        assert_eq!(t.iter().find(|(_, k)| *k == "fn").unwrap().0, "sum");
        assert_eq!(t.iter().find(|(s, _)| *s == "from").unwrap().1, "kw");
        // Sorted and not overlapping.
        assert!(moved.windows(2).all(|w| w[0].0.end <= w[1].0.start));
    }

    #[test]
    fn a_leading_comment_stays_on_its_line_with_the_real_highlighter() {
        let sql = "-- Revenue by country, last 7 days\nselect c.country, sum(o.total) as revenue\n  from orders o\n group by c.country;";
        let theme = HighlightTheme::default_light();
        let toks = highlight_with(sql, &*theme);
        let (line, moved) = collapse(sql, &toks);
        let select = line.find("select").unwrap();
        assert!(moved.iter().any(|(r, t)| t.comment && r.start == 0), "the comment is marked");
        for (r, t) in &moved {
            if r.end > select {
                assert!(!t.comment, "{:?} after the comment is not comment", &line[r.clone()]);
            }
        }
        // The preview keeps the lines, the comment on the first only.
        let lines = preview_lines(sql, &toks, PREVIEW_LINES);
        assert_eq!(lines.len(), 4);
        assert_eq!(lines[1].text, "select c.country, sum(o.total) as revenue");
        assert!(lines[0].toks.iter().all(|(_, t)| t.comment));
        assert!(lines[1].toks.iter().all(|(_, t)| !t.comment));
    }

    /// `sql` from the shared highlighter and from a new one. Other tests run
    /// the theme init, which registers Jnana's SQL patterns, on other
    /// threads at any moment; a pair made across a registration is made
    /// again.
    fn shared_and_new(sql: &str, theme: &HighlightTheme) -> (Spans<Tok>, Spans<Tok>) {
        loop {
            let query = sql_query();
            let shared = highlight_with(sql, theme);
            let mut h = SyntaxHighlighter::new("sql");
            h.update(None, &Rope::from(sql), None);
            let new = tokens(sql, h.styles(&(0..sql.len()), theme));
            if sql_query() == query {
                return (shared, new);
            }
        }
    }

    #[test]
    fn the_shared_highlighter_styles_each_text_as_a_new_one_would() {
        let theme = HighlightTheme::default_light();
        // Longer, shorter, a prefix of the one before, one that ends where
        // the last one's nodes would start, and the same text twice.
        let texts = [
            "-- Revenue\nselect c.country, sum(o.total) from orders o join customers c on c.id = o.customer_id;",
            "select 1",
            "select 1 from t where name = 'x'",
            "select 1 from t",
            "update orders set status = 'shipped' where id = 199871;",
            "update orders set status = 'shipped' where id = 199871;",
            "/* block */ delete from order_items where order_id in (1, 2);",
            "select",
        ];
        for _ in 0..5 {
            for sql in texts {
                let (shared, new) = shared_and_new(sql, &theme);
                assert_eq!(shared, new, "{sql:?}");
            }
        }
    }

    /// The flake of 10 Dec: `c` in `c.country` Plum and `1` green from the
    /// shared highlighter, plain and blue from a new one. The shared one had
    /// been made before another test registered Jnana's SQL patterns; it is
    /// now made again when the registered query changes.
    #[test]
    fn the_shared_highlighter_follows_the_registered_sql_patterns() {
        let mut cell = None;
        shared(&mut cell, "kit".into());
        assert_eq!(cell.as_ref().map(|s| s.query.clone()), Some("kit".into()));
        shared(&mut cell, "jnana".into());
        assert_eq!(cell.as_ref().map(|s| s.query.clone()), Some("jnana".into()), "made again for the new patterns");
    }

    /// What the shared highlighter parsed before never changes how it styles
    /// the next text, whatever came before (many texts, in turn).
    #[test]
    fn what_was_highlighted_before_never_changes_the_next_text() {
        let theme = HighlightTheme::default_light();
        let checked = "-- Revenue\nselect c.country, sum(o.total) from orders o join customers c on c.id = o.customer_id;";
        let befores: Vec<String> = (0..40)
            .map(|i| match i % 5 {
                0 => format!("-- report {i}\nselect c.country, sum(o.total) as revenue_{i}\n  from orders o\n  join customers c on c.id = o.customer_id\n where o.total > {i}\n group by c.country;"),
                1 => "-- Revenue by country, last 7 days\nselect c.country, sum(o.total) as revenue\n  from orders o\n group by c.country;".to_string(),
                2 => format!("update orders set status = 'shipped' where id = {i};"),
                3 => "select".to_string(),
                _ => "/* block */ delete from order_items where order_id in (1, 2);".to_string(),
            })
            .collect();
        for before in &befores {
            highlight_with(before, &*theme);
            let (shared, new) = shared_and_new(checked, &theme);
            assert_eq!(shared, new, "after {before:?}");
        }
    }

    #[test]
    fn two_hundred_queries_highlight_quickly() {
        // The Recent view lists up to 200 queries; making a highlighter per
        // query took about 13 s. Generous bound: debug build, busy machine.
        let theme = HighlightTheme::default_light();
        let queries: Vec<String> = (0..200)
            .map(|i| format!("-- report {i}\nselect c.country, sum(o.total) as revenue_{i}\n  from orders o\n  join customers c on c.id = o.customer_id\n where o.total > {i}\n group by c.country;"))
            .collect();
        let started = std::time::Instant::now();
        for sql in &queries {
            assert!(!highlight_with(sql, &*theme).is_empty());
        }
        let took = started.elapsed();
        assert!(took < std::time::Duration::from_secs(2), "200 queries took {took:?}");
    }

    #[test]
    fn a_tab_preview_is_highlighted_and_its_more_line_kept_plain() {
        let theme = HighlightTheme::default_light();
        let lines: Vec<SharedString> = ["-- orders", "select id, total", "  from orders", "… 9 more lines"].map(SharedString::from).to_vec();
        let out = text_lines_with(&lines, &*theme);
        let texts: Vec<&str> = out.iter().map(|l| l.text.as_ref()).collect();
        assert_eq!(texts, vec!["-- orders", "select id, total", "  from orders", "… 9 more lines"], "the lines as given");
        assert!(out[0].toks.iter().all(|(_, t)| t.comment), "the comment line");
        assert!(out[1].toks.iter().all(|(_, t)| !t.comment), "the comment ends with its line");
        assert!(
            out[1].toks.iter().any(|(r, t)| &out[1].text[r.clone()] == "select" && t.style.color.is_some()),
            "select is coloured"
        );
        assert!(out[3].more && out[3].toks.is_empty(), "the more line stays plain");
        assert!(!out[2].more);
        // No more line: every line highlighted.
        let short = text_lines_with(&lines[1..3], &*theme);
        assert_eq!(short.len(), 2);
        assert!(short.iter().all(|l| !l.more));
        assert!(is_more_line("… 12 more lines") && !is_more_line("…select"));
    }

    #[test]
    fn the_budget_spends_a_few_per_frame_and_owes_the_rest() {
        let b = Budget::default();
        b.start(2);
        assert!(b.take(false, true) && b.take(false, true), "two rows this frame");
        assert!(!b.take(false, true), "the third waits");
        assert!(b.pending(), "and asks for another frame");
        assert!(b.take(true, true), "the selected row and the preview always");
        b.start(2);
        assert!(!b.pending(), "a new frame owes nothing yet");
        // Before the shared highlighter is made, nothing is highlighted, not
        // even what is forced: making it is the slow part.
        assert!(!b.take(true, false));
        assert!(b.pending());
    }

    #[test]
    fn a_late_match_after_non_ascii_text_cuts_on_a_character() {
        // Characters before the match take several bytes each; the window is
        // found by characters and cut on a character boundary.
        let line = "select 'äöü€ — naïve résumé' as note, '日本語のテキスト' as jp from orders o where o.customer_id = 1";
        let m = matcher::substring("customer_id", line).unwrap();
        assert!(m.hits[0] > ROW_CHARS);
        let start = window_start(line, &m.hits).expect("moved");
        assert!(line.is_char_boundary(start));
        let plain = gpui_kit::hsla(0., 0., 0., 1.);
        let muted = gpui_kit::hsla(0., 0., 0.5, 1.);
        let hl = QueryHl { line: line.into(), line_toks: vec![(0..6, tok(0.6, false))], lines: Vec::new() };
        let matches = matcher::byte_ranges(line, &m.hits);
        let (text, styles) = row_line(&hl, &matches, &m.hits, true, plain, muted);
        for (r, _) in &styles {
            assert!(text.is_char_boundary(r.start) && text.is_char_boundary(r.end), "{r:?} in {text:?}");
        }
        let u = &styles.iter().find(|(_, s)| s.underline.is_some()).unwrap().0;
        assert_eq!(&text[u.clone()], "customer_id");
    }

    #[test]
    fn a_very_long_statement_collapses_like_the_row_label_and_keeps_its_ranges_inside() {
        let sql: String = (0..400).map(|i| format!("select col_{i},\n  'x' from t{i};\n")).collect();
        let spans: Vec<(Range<usize>, u8)> = vec![(0..sql.len() / 2, 1), (sql.len() / 2..sql.len(), 2)];
        let (line, moved) = collapse(&sql, &spans);
        assert_eq!(line, sources::one_line(&sql), "capped the same way as the label the hits are on");
        assert!(line.len() < sql.len());
        assert!(moved.iter().all(|(r, _)| r.end <= line.len() && line.is_char_boundary(r.start) && line.is_char_boundary(r.end)));
        assert!(moved.windows(2).all(|w| w[0].0.end <= w[1].0.start));
    }

    #[test]
    fn preview_lines_are_trimmed_and_capped() {
        let sql = "\nselect 1\n  from t;  \n\n";
        let lines = preview_lines(sql, &[], PREVIEW_LINES);
        let texts: Vec<&str> = lines.iter().map(|l| l.text.as_ref()).collect();
        assert_eq!(texts, vec!["select 1", "  from t;"]);
        let long: String = (0..20).map(|i| format!("select {i};\n")).collect();
        let lines = preview_lines(&long, &[], 12);
        assert_eq!(lines.len(), 12);
        assert!(lines[11].more);
        assert_eq!(lines[11].text, "… 9 more lines");
    }

    #[test]
    fn a_late_match_moves_the_line_to_just_before_it() {
        let line = "select c.country, sum(o.total) as revenue from orders o join customers c on c.id = o.customer_id";
        // Early: the line is shown from its start.
        let early = matcher::substring("orders", line).unwrap();
        assert_eq!(window_start(line, &early.hits), None);
        // Late: past what the row shows.
        let late = matcher::substring("customer_id", line).unwrap();
        assert!(late.hits[0] > ROW_CHARS);
        let start = window_start(line, &late.hits).expect("moved");
        assert!(line[..start].ends_with(' '), "starts on a word: {:?}", &line[start..]);
        let lead = line[start..].chars().count() - line[late.hits[0]..].chars().count();
        assert!(lead <= LEAD_CHARS + 12 && lead >= LEAD_CHARS, "a few words before the match: {lead}");
        assert!(lead + MORE.chars().count() + late.hits.len() < ROW_CHARS, "the match shows before the ellipsis");

        // The row's line: "… " muted, then the rest, the styles moved along.
        let plain = gpui_kit::hsla(0., 0., 0., 1.);
        let muted = gpui_kit::hsla(0., 0., 0.5, 1.);
        let hl = QueryHl { line: line.into(), line_toks: vec![(0..6, tok(0.6, false))], lines: Vec::new() };
        let matches = matcher::byte_ranges(line, &late.hits);
        let (text, styles) = row_line(&hl, &matches, &late.hits, false, plain, muted);
        assert!(text.starts_with(MORE));
        assert_eq!(&text[MORE.len()..], &line[start..]);
        assert_eq!(styles[0], (0..MORE.len(), HighlightStyle { color: Some(muted), ..Default::default() }));
        let m = &styles.iter().find(|(_, s)| s.underline.is_some()).unwrap().0;
        assert_eq!(&text[m.clone()], "customer_id");
    }

    #[test]
    fn a_match_keeps_its_token_colour() {
        let kw = tok(0.6, false);
        let com = tok(0.3, true);
        let line = "-- hi select orders";
        let toks = vec![(0..5, com.clone()), (6..12, kw.clone())];
        let plain = gpui_kit::hsla(0., 0., 0.1, 1.);
        let muted = gpui_kit::hsla(0., 0., 0.5, 1.);
        // "lect ord": inside the keyword, then the space, then plain text.
        let m = matcher::substring("lect ord", line).unwrap();
        let matches = matcher::byte_ranges(line, &m.hits);
        let styles = emphasize(&resolve(&toks, false, muted), &matches, line.len(), plain);
        let got = texts(line, &styles);
        assert_eq!(got[0], ("-- hi", com.style), "unmatched tokens unchanged");
        assert_eq!(got[1], ("se", kw.style));
        let (text, s) = got[2];
        assert_eq!(text, "lect");
        assert_eq!(s.color, kw.style.color, "the keyword's colour, not the accent");
        assert_eq!(s.font_weight, Some(FontWeight::SEMIBOLD));
        assert_eq!(s.underline.unwrap().color, kw.style.color, "underlined in the same colour");
        assert_eq!(s.underline.unwrap().thickness, px(1.));
        let (text, s) = got[3];
        assert_eq!(text, " ord");
        assert_eq!(s.color, None, "plain text stays plain");
        assert_eq!(s.underline.unwrap().color, Some(plain));
        assert!(styles.windows(2).all(|w| w[0].0.end <= w[1].0.start), "sorted, not overlapping");

        // Selected: the comment turns muted, still italic; the rest keep theirs.
        let italic = Tok { style: HighlightStyle { font_style: Some(gpui_kit::FontStyle::Italic), ..com.style }, comment: true };
        let sel = resolve(&[(0..5, italic), (6..12, kw.clone())], true, muted);
        assert_eq!(sel[0].1.color, Some(muted));
        assert_eq!(sel[0].1.font_style, Some(gpui_kit::FontStyle::Italic));
        assert_eq!(sel[1].1, kw.style);
        assert_eq!(resolve(&toks, false, muted)[0].1, com.style, "only on the selected row");
    }
}
