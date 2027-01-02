//! StatementFold: when a long statement folds in a block, what of it stays in
//! sight and what the line that opens it says (board `terminal-long-query`):
//! for a statement what `RowReveal` is for a result.
//!
//! - It is measured in rows as drawn, since those are what one scrolls
//!   through: one line of 4,000 characters is as long as forty short ones.
//! - It folds from 16 rows and shows the first 8. So folding always saves
//!   seven rows or more, and a statement a little over the limit is shown.
//! - Its last line is not shown: it is often only ");", and what stands under
//!   the first lines must be the line that opens the rest.
//! - The line that failed stays in sight, wherever it is.
//!
//! Not here: how the lines are drawn (`StatementLines`), whether a statement
//! is open (the screen keeps it), and which never fold: one still being typed,
//! one the user is asked to decide on (the screen's).

/// Rows as drawn from which a statement folds.
const FROM: usize = 16;
/// Rows as drawn that stay in sight.
const SHOWN: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatementFold {
    /// The statement's own lines, as written.
    lines: usize,
    characters: usize,
    /// Its first lines in sight, and the rows the last of them keeps when it
    /// is cut.
    shown: usize,
    cut: Option<usize>,
    failed: Option<usize>,
}

impl StatementFold {
    /// How a statement folds; `None`: it is short enough to show whole.
    /// `lines`: the characters of each line as written, without what Jnana
    /// adds after them. `room`: the characters a drawn row has. `failed`: the
    /// line the server's error names, from 0.
    pub fn of(lines: impl IntoIterator<Item = usize>, room: usize, failed: Option<usize>) -> Option<Self> {
        let lines: Vec<usize> = lines.into_iter().collect();
        let room = room.max(1);
        let rows = |characters: usize| characters.div_ceil(room).max(1);
        if lines.iter().map(|c| rows(*c)).sum::<usize>() < FROM {
            return None;
        }
        let (mut shown, mut cut, mut left) = (0, None, SHOWN);
        for characters in &lines {
            shown += 1;
            let needs = rows(*characters);
            if needs >= left {
                cut = (needs > left).then_some(left);
                break;
            }
            left -= needs;
        }
        // Line breaks count: they are characters of the statement.
        let characters = lines.iter().sum::<usize>() + lines.len() - 1;
        Some(Self { lines: lines.len(), characters, shown, cut, failed: failed.filter(|line| (shown..lines.len()).contains(line)) })
    }

    /// Whether a folded statement draws its line `line` (from 0), rows past
    /// its own included: a screen need not build the others.
    pub fn draws(&self, line: usize) -> bool {
        line < self.shown || line >= self.lines || self.failed == Some(line)
    }

    /// The statement's own lines.
    pub(crate) fn lines(&self) -> usize {
        self.lines
    }

    /// The lines in sight from its start.
    pub(crate) fn shown(&self) -> usize {
        self.shown
    }

    /// The rows the last line in sight keeps, when it is longer.
    pub(crate) fn last_shown_rows(&self) -> Option<usize> {
        self.cut
    }

    /// The line that failed, when it lies behind the fold.
    pub(crate) fn failed(&self) -> Option<usize> {
        self.failed
    }

    /// What the line that opens it says (its text, then its accessible
    /// label): "Show all 214 lines"; its characters when no whole line is
    /// behind it.
    pub fn show_all_words(&self) -> (String, String) {
        let more = self.lines - self.shown;
        if more == 0 {
            let all = jnana_db::fmt::counted(self.characters as u64, "character");
            return (format!("Show all {all}"), format!("Show all {all} of the query"));
        }
        let all = jnana_db::fmt::counted(self.lines as u64, "line");
        (format!("Show all {all}"), format!("Show all {all} of the query ({more} more)"))
    }

    /// What folds it back says (its text, then its accessible label).
    pub fn show_less_words(&self) -> (String, String) {
        ("Show fewer lines".into(), "Show fewer lines: the query's first lines".into())
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{IntoElement as _, TestAppContext, px};

    use super::*;
    use crate::system::{ShowAllLine, StatementLines, StatementRow, harness};

    const ROOM: usize = 100;

    #[test]
    fn it_folds_only_where_that_saves_much() {
        assert_eq!(StatementFold::of([40; 12], ROOM, None), None, "twelve lines are shown whole");
        assert_eq!(StatementFold::of([40; 15], ROOM, None), None);
        let fold = StatementFold::of([40; 214], ROOM, None).expect("folds");
        assert_eq!(fold.show_all_words(), ("Show all 214 lines".into(), "Show all 214 lines of the query (206 more)".into()));
        assert!(StatementFold::of([40; 16], ROOM, None).is_some());
        assert_eq!(fold.show_less_words().0, "Show fewer lines");
    }

    /// What a screen needs to build: the first lines, the one that failed and
    /// the rows past the statement's own.
    #[test]
    fn it_says_which_lines_a_folded_one_draws() {
        let fold = StatementFold::of([40; 214], ROOM, Some(179)).expect("folds");
        let drawn: Vec<usize> = (0..216).filter(|line| fold.draws(*line)).collect();
        assert_eq!(drawn, [0, 1, 2, 3, 4, 5, 6, 7, 179, 214, 215]);
    }

    /// Rows as drawn: one endless line folds, and so do a few in a narrow
    /// pane that are short in a wide one.
    #[test]
    fn a_long_line_counts_as_the_rows_it_takes() {
        let one = StatementFold::of([4_000], ROOM, None).expect("folds");
        assert_eq!(one.show_all_words().0, "Show all 4,000 characters");
        assert_eq!(StatementFold::of([90; 9], ROOM, None), None);
        assert!(StatementFold::of([90; 9], 40, None).is_some());
    }

    fn lines(n: usize) -> Vec<StatementRow> {
        (0..n).map(|n| StatementRow::Faded(format!("line {n}"))).collect()
    }

    fn height(cx: &mut TestAppContext, width: f32, build: impl Fn() -> StatementLines + 'static) -> gpui_kit::Pixels {
        let window = harness::mount_sized(cx, width, 900., move |_, _| build().labelled("sql", "the query").into_any_element());
        harness::look(cx, window, |window, _| window.find("sql").bounds().size.height)
    }

    fn all(fold: &StatementFold) -> ShowAllLine {
        ShowAllLine::new("all", fold.show_all_words(), |_, _, _| {})
    }

    /// Folded: eight lines and the line that opens it, then what Jnana adds
    /// after a statement. Opened: every line and the line that folds it.
    #[gpui_kit::test]
    fn folded_it_is_its_first_lines_and_the_line_that_opens_it(cx: &mut TestAppContext) {
        let fold = StatementFold::of([6; 20], ROOM, None).expect("folds");
        let near = |a: gpui_kit::Pixels, rows: f32| assert!((a - px(22.) * rows).abs() <= px(1.), "{a:?} for {rows} rows");
        near(height(cx, 760., move || StatementLines::new(lines(20)).folded(fold, all(&fold))), 9.);
        near(height(cx, 760., move || StatementLines::new(lines(21)).folded(fold, all(&fold))), 10.);
        near(height(cx, 760., move || StatementLines::new(lines(20)).opened(fold, ShowAllLine::less("less", fold.show_less_words(), |_, _, _| {}))), 21.);
    }

    /// The line that failed stays in sight under its number.
    #[gpui_kit::test]
    fn the_line_that_failed_stays_in_sight(cx: &mut TestAppContext) {
        let fold = StatementFold::of([6; 20], ROOM, Some(17)).expect("folds");
        let window = harness::mount_sized(cx, 760., 900., move |_, _| {
            let rows = (0..20).map(|n| StatementRow::Comment { id: ("row", n as usize).into(), said: None, text: "total,".into() }).collect();
            StatementLines::new(rows).folded(fold, all(&fold)).into_any_element()
        });
        harness::look(cx, window, |window, _| {
            // Counted from 1 for people: the eighteenth line.
            let number = window.find("failed-line");
            assert_eq!(number.label(), Some("line 18"));
            let row = |n: usize| window.try_find(("row", n)).map(|row| row.bounds());
            assert!(row(17).expect("the line itself").top() >= number.bounds().bottom(), "under its number");
            assert!(row(7).is_some() && row(8).is_none() && row(16).is_none() && row(18).is_none(), "the rest is behind the fold");
            assert!(window.find("all").bounds().top() >= row(17).expect("the line itself").bottom(), "the line that opens it stands last");
        });
        let early = StatementFold::of([6; 20], ROOM, Some(3)).expect("folds");
        assert_eq!(height(cx, 760., move || StatementLines::new(lines(20)).folded(early, all(&early))), px(22.) * 9., "already in sight: said once");
    }

    /// One endless line is cut after eight rows.
    #[gpui_kit::test]
    fn one_endless_line_is_cut(cx: &mut TestAppContext) {
        let text = "id, ".repeat(1_000);
        let fold = StatementFold::of([text.len()], 50, None).expect("folds");
        let tall = height(cx, 400., move || StatementLines::new(vec![StatementRow::Typed { text: text.clone(), highlights: Vec::new() }]).folded(fold, all(&fold)));
        assert!(tall <= px(22.) * 9. + px(1.), "{tall:?}");
    }
}
