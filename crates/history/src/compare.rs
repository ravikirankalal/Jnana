//! Compare by result shape (decision 7): what two runs' results say side by
//! side, with no line-by-line diff anywhere.
//!
//! - **Cell** (one row, one column): the two values, the change, and the
//!   value across the kept runs.
//! - **Row** (one row): a record view, one line per column with A and B.
//! - **Table**: the diff inside the grid, rows aligned by the labelled key.
//! - **Message** (either run kept no result): the two run records.
//!
//! A is always the older run. Pure: the tab loads the results off the UI
//! thread and hands them here.

use jnana_db::ResultSet;
use jnana_db::history::{KeyRule, ResultDiff, RowChange, RunRecord};

/// The shape of a result, and so of a compare.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Shape {
    Cell,
    Row,
    Table,
    Message,
}

impl Shape {
    /// The compare header's tag.
    pub fn label(self) -> &'static str {
        match self {
            Shape::Cell => "Cell result",
            Shape::Row => "Row result",
            Shape::Table => "Table result",
            Shape::Message => "Message result",
        }
    }
}

/// The shape of one kept result: cell for 1 × 1, row for one row, else table.
pub fn shape_of(rs: &ResultSet) -> Shape {
    match (rs.row_count(), rs.columns.len()) {
        (1, 1) => Shape::Cell,
        (1, _) => Shape::Row,
        _ => Shape::Table,
    }
}

/// The shape two runs are compared by: a message compare when either kept no
/// result, a table when their shapes differ.
pub fn compare_shape(a: Option<&ResultSet>, b: Option<&ResultSet>) -> Shape {
    match (a, b) {
        (Some(a), Some(b)) => {
            let (sa, sb) = (shape_of(a), shape_of(b));
            if sa == sb { sa } else { Shape::Table }
        }
        _ => Shape::Message,
    }
}

/// Orders two runs so the older is A.
pub fn older_first<'a>(x: &'a RunRecord, y: &'a RunRecord) -> (&'a RunRecord, &'a RunRecord) {
    if (y.at, y.id) < (x.at, x.id) { (y, x) } else { (x, y) }
}

// ---------------------------------------------------------------------------
// Numbers
// ---------------------------------------------------------------------------

fn number(v: &str) -> Option<f64> {
    let t = v.trim();
    if t.is_empty() {
        return None;
    }
    t.parse::<f64>().ok().filter(|n| n.is_finite())
}

/// Decimal places written in `v` ("583.75" → 2).
fn places(v: &str) -> usize {
    v.trim().split_once('.').map_or(0, |(_, f)| f.trim_end_matches(|c: char| !c.is_ascii_digit()).len())
}

/// "+114", "−12.50", "0": a change written with its sign, at the
/// precision of the values.
pub fn signed(delta: f64, places: usize) -> String {
    let abs = format!("{:.*}", places, delta.abs());
    let zero = abs.chars().all(|c| c == '0' || c == '.');
    if zero {
        abs
    } else if delta > 0.0 {
        format!("+{abs}")
    } else {
        format!("−{abs}")
    }
}

/// "+7.6%"; `None` from zero.
pub fn percent(a: f64, b: f64) -> Option<String> {
    (a != 0.0).then(|| {
        let p = (b - a) / a.abs() * 100.0;
        let s = signed(p, 1);
        format!("{s}%")
    })
}

/// How one value changed into another, in a word or a number: "+583.75",
/// "later", "earlier", "changed". `None` when equal.
pub fn change_word(a: Option<&str>, b: Option<&str>) -> Option<String> {
    if a == b {
        return None;
    }
    let (Some(a), Some(b)) = (a, b) else { return Some("changed".into()) };
    // Whole numbers exactly: an int8 count or id past 2^53 would lose its
    // last digits as f64 and read "0".
    if let (Ok(x), Ok(y)) = (a.trim().parse::<i128>(), b.trim().parse::<i128>()) {
        let d = y - x;
        return Some(match d.cmp(&0) {
            std::cmp::Ordering::Greater => format!("+{d}"),
            std::cmp::Ordering::Less => format!("−{}", d.unsigned_abs()),
            std::cmp::Ordering::Equal => "0".into(),
        });
    }
    if let (Some(x), Some(y)) = (number(a), number(b)) {
        return Some(signed(y - x, places(a).max(places(b))));
    }
    // ISO dates and timestamps compare as text.
    if looks_like_time(a) && looks_like_time(b) {
        return Some(if b > a { "later".into() } else { "earlier".into() });
    }
    Some("changed".into())
}

fn looks_like_time(v: &str) -> bool {
    let b = v.as_bytes();
    b.len() >= 10 && b[..4].iter().all(u8::is_ascii_digit) && b[4] == b'-' && b[7] == b'-'
}

// ---------------------------------------------------------------------------
// Cell
// ---------------------------------------------------------------------------

/// Two runs' one value.
#[derive(Debug, Clone, PartialEq)]
pub struct CellCompare {
    pub column: String,
    /// "count · int8 in both runs", "count · int4 → int8".
    pub type_note: String,
    pub a: Option<String>,
    pub b: Option<String>,
    /// "+114" (numbers), else "changed"; `None` when the same.
    pub change: Option<String>,
    /// "+7.6%" for numbers.
    pub percent: Option<String>,
}

pub fn cell_compare(a: &ResultSet, b: &ResultSet) -> CellCompare {
    let column = b.columns.first().map(|c| c.name.clone()).unwrap_or_default();
    let (ta, tb) = (a.columns.first().map(|c| c.type_name.as_str()).unwrap_or(""), b.columns.first().map(|c| c.type_name.as_str()).unwrap_or(""));
    let type_note = if ta == tb { format!("{column} · {tb} in both runs") } else { format!("{column} · {ta} → {tb}") };
    let (va, vb) = (a.cell(0, 0), b.cell(0, 0));
    let percent = match (va.and_then(number), vb.and_then(number)) {
        (Some(x), Some(y)) if va != vb => percent(x, y),
        _ => None,
    };
    CellCompare { column, type_note, a: va.map(str::to_string), b: vb.map(str::to_string), change: change_word(va, vb), percent }
}

/// One point of a cell's value across the kept runs.
#[derive(Debug, Clone, PartialEq)]
pub struct TrendPoint {
    pub run: jnana_db::history::HistoryRunId,
    pub at: chrono::DateTime<chrono::Local>,
    pub value: f64,
    /// The value as the server wrote it.
    pub text: String,
}

/// The numeric points of `values` (run, time, value text), oldest first.
/// A value that is not a number leaves no point.
pub fn trend_points(
    values: impl IntoIterator<Item = (jnana_db::history::HistoryRunId, chrono::DateTime<chrono::Local>, Option<String>)>,
) -> Vec<TrendPoint> {
    let mut out: Vec<TrendPoint> = values
        .into_iter()
        .filter_map(|(run, at, text)| {
            let text = text?;
            Some(TrendPoint { run, at, value: number(&text)?, text })
        })
        .collect();
    out.sort_by_key(|p| (p.at, p.run));
    out
}

// ---------------------------------------------------------------------------
// Row
// ---------------------------------------------------------------------------

/// How one field of a row changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldState {
    Same,
    Changed,
    Added,
    Removed,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FieldRow {
    pub column: String,
    pub type_name: String,
    pub state: FieldState,
    /// `None` when the column is not in that run (or the value is NULL and
    /// the column is there: see [`Self::in_a`]).
    pub a: Option<String>,
    pub b: Option<String>,
    pub in_a: bool,
    pub in_b: bool,
    /// "+583.75", "later", "column added", "changed · retyped int4 → int8".
    pub change: String,
}

/// A row compare: the fields in B's column order, A's removed columns where
/// they were.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RowCompare {
    pub fields: Vec<FieldRow>,
    pub changed: usize,
    pub added: usize,
    pub removed: usize,
    pub same: usize,
}

impl RowCompare {
    /// The fold line under the changed fields: "3 unchanged fields: id, name, tier".
    pub fn unchanged_note(&self) -> Option<String> {
        let names: Vec<&str> = self.fields.iter().filter(|f| f.state == FieldState::Same).map(|f| f.column.as_str()).collect();
        (!names.is_empty()).then(|| {
            let word = if names.len() == 1 { "unchanged field" } else { "unchanged fields" };
            format!("{} {word}: {}", names.len(), names.join(", "))
        })
    }
}

/// Column names in B's order, with A's removed columns inserted where they
/// stood in A.
fn merged_columns(a: &ResultSet, b: &ResultSet) -> Vec<(String, Option<usize>, Option<usize>)> {
    let mut out: Vec<(String, Option<usize>, Option<usize>)> =
        b.columns.iter().enumerate().map(|(bi, c)| (c.name.clone(), a.columns.iter().position(|x| x.name == c.name), Some(bi))).collect();
    for (ai, c) in a.columns.iter().enumerate() {
        if !b.columns.iter().any(|x| x.name == c.name) {
            out.insert(ai.min(out.len()), (c.name.clone(), Some(ai), None));
        }
    }
    out
}

pub fn row_compare(a: &ResultSet, b: &ResultSet) -> RowCompare {
    let mut out = RowCompare::default();
    for (name, ai, bi) in merged_columns(a, b) {
        let va = ai.and_then(|i| a.cell(0, i)).map(str::to_string);
        let vb = bi.and_then(|i| b.cell(0, i)).map(str::to_string);
        let ta = ai.map(|i| a.columns[i].type_name.clone());
        let tb = bi.map(|i| b.columns[i].type_name.clone());
        let (state, change) = match (ai, bi) {
            (None, _) => (FieldState::Added, "column added".to_string()),
            (_, None) => (FieldState::Removed, "column removed".to_string()),
            _ => {
                let retyped = ta != tb;
                match change_word(va.as_deref(), vb.as_deref()) {
                    None if !retyped => (FieldState::Same, String::new()),
                    word => {
                        let mut text = word.unwrap_or_else(|| "same value".into());
                        if retyped {
                            text = format!("{text} · retyped {} → {}", ta.clone().unwrap_or_default(), tb.clone().unwrap_or_default());
                        }
                        (FieldState::Changed, text)
                    }
                }
            }
        };
        match state {
            FieldState::Same => out.same += 1,
            FieldState::Changed => out.changed += 1,
            FieldState::Added => out.added += 1,
            FieldState::Removed => out.removed += 1,
        }
        out.fields.push(FieldRow {
            column: name,
            type_name: tb.or(ta).unwrap_or_default(),
            state,
            a: va,
            b: vb,
            in_a: ai.is_some(),
            in_b: bi.is_some(),
            change,
        });
    }
    out
}

// ---------------------------------------------------------------------------
// Table
// ---------------------------------------------------------------------------

/// A column of the table diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ColumnState {
    Same,
    Added,
    Removed,
    Retyped { old: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffColumn {
    pub name: String,
    pub type_name: String,
    pub state: ColumnState,
    pub a: Option<usize>,
    pub b: Option<usize>,
}

impl DiffColumn {
    /// The header's second line: "int8", "added · int8", "removed · text",
    /// "retyped int4 → int8".
    pub fn tag(&self) -> String {
        match &self.state {
            ColumnState::Same => self.type_name.clone(),
            ColumnState::Added => format!("added · {}", self.type_name),
            ColumnState::Removed => format!("removed · {}", self.type_name),
            ColumnState::Retyped { old } => format!("retyped {old} → {}", self.type_name),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RowState {
    Same,
    Added,
    Removed,
    Changed,
}

impl RowState {
    /// The "Row" column's tag (nothing for an unchanged row).
    pub fn tag(self) -> &'static str {
        match self {
            RowState::Same => "",
            RowState::Added => "added",
            RowState::Removed => "removed",
            RowState::Changed => "changed",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffRow {
    pub state: RowState,
    pub a: Option<usize>,
    pub b: Option<usize>,
}

/// The table diff the grid shows.
#[derive(Debug, Clone, PartialEq)]
pub struct TableDiff {
    pub columns: Vec<DiffColumn>,
    pub rows: Vec<DiffRow>,
    pub added: usize,
    pub removed: usize,
    pub changed: usize,
    pub unchanged: usize,
    /// How rows were matched: the recorded key's label ("Rows aligned by the
    /// primary key (id)"), the column the diff fell back to, or content.
    pub alignment: String,
}

/// The compare's alignment line. `key`: the newer run's recorded rule; the
/// diff falls back to another column (or content) when its values repeat.
pub fn alignment(diff: &ResultDiff, key: &KeyRule) -> String {
    match &diff.key_column {
        Some(k) if *k == key.columns().join(", ") => key.label(),
        Some(k) => format!("Rows aligned by {k}"),
        None => KeyRule::None.label(),
    }
}

impl TableDiff {
    pub fn new(a: &ResultSet, b: &ResultSet, diff: &ResultDiff, key: &KeyRule) -> Self {
        let columns = merged_columns(a, b)
            .into_iter()
            .map(|(name, ai, bi)| {
                let ta = ai.map(|i| a.columns[i].type_name.clone());
                let tb = bi.map(|i| b.columns[i].type_name.clone());
                let state = match (&ta, &tb) {
                    (None, _) => ColumnState::Added,
                    (_, None) => ColumnState::Removed,
                    (Some(x), Some(y)) if x != y => ColumnState::Retyped { old: x.clone() },
                    _ => ColumnState::Same,
                };
                DiffColumn { name, type_name: tb.or(ta).unwrap_or_default(), state, a: ai, b: bi }
            })
            .collect();
        let rows = diff
            .rows
            .iter()
            .map(|r| match *r {
                RowChange::Same { old, new } => DiffRow { state: RowState::Same, a: Some(old), b: Some(new) },
                RowChange::Added { new } => DiffRow { state: RowState::Added, a: None, b: Some(new) },
                RowChange::Removed { old } => DiffRow { state: RowState::Removed, a: Some(old), b: None },
                RowChange::Changed { old, new, .. } => DiffRow { state: RowState::Changed, a: Some(old), b: Some(new) },
            })
            .collect();
        let alignment = alignment(diff, key);
        TableDiff { columns, rows, added: diff.added, removed: diff.removed, changed: diff.changed, unchanged: diff.unchanged, alignment }
    }

    /// The value a cell of the grid shows (B's, else A's for a removed row
    /// or column), and A's value when the cell changed.
    pub fn cell<'a>(&self, a: &'a ResultSet, b: &'a ResultSet, row: &DiffRow, col: &DiffColumn) -> (Option<&'a str>, Option<Option<&'a str>>) {
        let va = row.a.zip(col.a).and_then(|(r, c)| a.cell(r, c));
        let vb = row.b.zip(col.b).and_then(|(r, c)| b.cell(r, c));
        match (row.b.zip(col.b), row.a.zip(col.a)) {
            (Some(_), Some(_)) if va != vb => (vb, Some(va)),
            (Some(_), _) => (vb, None),
            (None, _) => (va, None),
        }
    }

    /// The rows shown: all, or only the ones that changed.
    pub fn shown(&self, only_changes: bool) -> Vec<usize> {
        (0..self.rows.len()).filter(|&i| !only_changes || self.rows[i].state != RowState::Same).collect()
    }

    /// "2 rows changed, 1 added, 1 removed; 3 column changes" (the change line).
    pub fn summary(&self) -> String {
        change_summary(self.changed, self.added, self.removed, self.columns.iter().filter(|c| c.state != ColumnState::Same).count())
    }
}

/// The change line's words for a table: "3 rows changed, 1 added", "1 row
/// removed; 1 column change", "Same rows; 2 column changes".
pub fn change_summary(changed: usize, added: usize, removed: usize, column_changes: usize) -> String {
    let mut parts: Vec<String> = Vec::new();
    let rows_word = |n: usize| if n == 1 { "row" } else { "rows" };
    for (n, what) in [(changed, "changed"), (added, "added"), (removed, "removed")] {
        if n > 0 {
            if parts.is_empty() {
                parts.push(format!("{n} {} {what}", rows_word(n)));
            } else {
                parts.push(format!("{n} {what}"));
            }
        }
    }
    let rows = if parts.is_empty() { None } else { Some(parts.join(", ")) };
    let columns = (column_changes > 0).then(|| format!("{column_changes} column {}", if column_changes == 1 { "change" } else { "changes" }));
    match (rows, columns) {
        (Some(r), Some(c)) => format!("{r}; {c}"),
        (Some(r), None) => r,
        (None, Some(c)) => format!("Same rows; {c}"),
        (None, None) => "Same result".into(),
    }
}

// ---------------------------------------------------------------------------
// Message
// ---------------------------------------------------------------------------

/// One line of the message compare card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageLine {
    pub label: &'static str,
    pub a: String,
    pub b: String,
    /// "now fails", "+12.0 ms"; `None` when the same.
    pub change: Option<String>,
}

/// Two run records side by side: outcome, message, rows, elapsed, where and when.
pub fn message_compare(a: &RunRecord, b: &RunRecord, now: chrono::DateTime<chrono::Local>) -> Vec<MessageLine> {
    let outcome = |r: &RunRecord| if r.ok { "✓ Ok".to_string() } else { "✕ Error".to_string() };
    let outcome_change = match (a.ok, b.ok) {
        (true, false) => Some("now fails".to_string()),
        (false, true) => Some("now succeeds".to_string()),
        _ => None,
    };
    // Rows a write affected, else the rows a read returned.
    let count = |r: &RunRecord| r.affected.or(r.rows);
    let rows = |r: &RunRecord| match (r.ok, count(r)) {
        (false, _) => "none, the statement failed".to_string(),
        (true, Some(n)) => jnana_db::fmt::count(n),
        (true, None) => "—".to_string(),
    };
    let rows_change = match (a.ok && b.ok, count(a), count(b)) {
        (true, Some(x), Some(y)) if x != y => Some(signed(y as f64 - x as f64, 0)),
        _ => None,
    };
    // What the server reported: the error verbatim, else the command tag.
    let message = |r: &RunRecord| match (&r.error, &r.command) {
        (Some(e), _) => e.text.clone(),
        (None, Some(c)) if r.ok => c.clone(),
        _ => r.summary.clone(),
    };
    let state = |r: &RunRecord| r.error.as_ref().and_then(|e| e.sqlstate.clone().or_else(|| e.code.clone())).unwrap_or_else(|| "—".into());
    let ms = |r: &RunRecord| jnana_db::fmt::duration(r.elapsed);
    let elapsed_change = {
        let d = b.elapsed.as_secs_f64() * 1000.0 - a.elapsed.as_secs_f64() * 1000.0;
        (a.elapsed != b.elapsed).then(|| format!("{} ms", signed(d, if d.abs() < 10.0 { 2 } else { 1 })))
    };
    let (ma, mb) = (message(a), message(b));
    // A different message is plain to see; the change column is for what
    // a word sums up.
    let (fa, fb) = (a.source.label(), b.source.label());
    let from_change = (fa != fb).then(|| "different source".to_string());
    let (ra, rb) = (crate::text::when_of(a, now), crate::text::when_of(b, now));
    vec![
        MessageLine { label: "Outcome", a: outcome(a), b: outcome(b), change: outcome_change },
        MessageLine { label: "Message", a: ma, b: mb, change: None },
        MessageLine { label: "Rows affected", a: rows(a), b: rows(b), change: rows_change },
        MessageLine { label: "Elapsed", a: ms(a), b: ms(b), change: elapsed_change },
        MessageLine { label: "SQLSTATE", a: state(a), b: state(b), change: None },
        MessageLine { label: "From", a: fa, b: fb, change: from_change },
        MessageLine { label: "Ran", a: ra, b: rb, change: None },
    ]
}

#[cfg(test)]
mod tests {
    use jnana_db::history::diff_results_by;

    use super::*;
    use crate::fixtures::{result, run};

    #[test]
    fn shapes_by_rows_and_columns() {
        assert_eq!(shape_of(&result(&[("count", "int8")], &[&["1616"]])), Shape::Cell);
        assert_eq!(shape_of(&result(&[("id", "int4"), ("name", "text")], &[&["1", "a"]])), Shape::Row);
        assert_eq!(shape_of(&result(&[("id", "int4")], &[&["1"], &["2"]])), Shape::Table);
        assert_eq!(shape_of(&result(&[("id", "int4")], &[])), Shape::Table);
    }

    #[test]
    fn mixed_shapes_compare_as_a_table_and_a_missing_result_as_a_message() {
        let cell = result(&[("count", "int8")], &[&["1"]]);
        let table = result(&[("count", "int8")], &[&["1"], &["2"]]);
        assert_eq!(compare_shape(Some(&cell), Some(&cell)), Shape::Cell);
        assert_eq!(compare_shape(Some(&cell), Some(&table)), Shape::Table);
        assert_eq!(compare_shape(Some(&cell), None), Shape::Message);
    }

    #[test]
    fn a_is_the_older_run() {
        let (old, new) = (run(1, 60, true, Some(1)), run(2, 0, true, Some(1)));
        let (a, b) = older_first(&new, &old);
        assert_eq!((a.id, b.id), (old.id, new.id));
    }

    #[test]
    fn a_cell_change_with_its_percent() {
        let c = cell_compare(&result(&[("count", "int8")], &[&["1502"]]), &result(&[("count", "int8")], &[&["1616"]]));
        assert_eq!(c.change.as_deref(), Some("+114"));
        assert_eq!(c.percent.as_deref(), Some("+7.6%"));
        assert_eq!(c.type_note, "count · int8 in both runs");
        let same = cell_compare(&result(&[("n", "int8")], &[&["5"]]), &result(&[("n", "int8")], &[&["5"]]));
        assert_eq!((same.change, same.percent), (None, None));
    }

    #[test]
    fn change_words_for_numbers_times_and_text() {
        assert_eq!(change_word(Some("1000.00"), Some("1583.75")).as_deref(), Some("+583.75"));
        assert_eq!(change_word(Some("12"), Some("7")).as_deref(), Some("−5"));
        assert_eq!(change_word(Some("2026-12-01 10:00"), Some("2026-12-04 09:00")).as_deref(), Some("later"));
        assert_eq!(change_word(Some("gold"), Some("silver")).as_deref(), Some("changed"));
        assert_eq!(change_word(Some("x"), Some("x")), None);
        assert_eq!(change_word(None, Some("x")).as_deref(), Some("changed"));
    }

    #[test]
    fn big_whole_numbers_change_exactly() {
        // Past 2^53 an f64 cannot tell these apart.
        assert_eq!(change_word(Some("9007199254740993"), Some("9007199254740994")).as_deref(), Some("+1"));
        assert_eq!(change_word(Some("12345678901234567890"), Some("12345678901234567889")).as_deref(), Some("−1"));
        assert_eq!(change_word(Some("-5"), Some("+5")).as_deref(), Some("+10"));
        // Same value written differently.
        assert_eq!(change_word(Some("007"), Some("7")).as_deref(), Some("0"));
        // Decimals keep their places.
        assert_eq!(change_word(Some("1.5"), Some("1.25")).as_deref(), Some("−0.25"));
        assert_eq!(percent(0.0, 5.0), None, "no percent from zero");
        assert_eq!(percent(-200.0, -100.0).as_deref(), Some("+50.0%"), "a rise from a negative is a rise");
    }

    #[test]
    fn a_row_compare_keeps_bs_order_with_removed_columns_in_place() {
        let a = result(&[("id", "int4"), ("old", "text"), ("total", "numeric")], &[&["1", "x", "1000.00"]]);
        let b = result(&[("id", "int4"), ("total", "numeric"), ("new", "text")], &[&["1", "1583.75", "y"]]);
        let r = row_compare(&a, &b);
        let names: Vec<&str> = r.fields.iter().map(|f| f.column.as_str()).collect();
        assert_eq!(names, ["id", "old", "total", "new"]);
        assert_eq!((r.same, r.changed, r.added, r.removed), (1, 1, 1, 1));
        assert_eq!(r.fields[2].change, "+583.75");
        assert_eq!(r.fields[3].change, "column added");
        assert_eq!(r.unchanged_note().as_deref(), Some("1 unchanged field: id"));
    }

    #[test]
    fn a_table_diff_tags_columns_and_rows() {
        let a = result(&[("id", "int4"), ("qty", "int4"), ("gone", "text")], &[&["1", "5", "g"], &["2", "6", "g"], &["3", "7", "g"]]);
        let b = result(&[("id", "int4"), ("qty", "int8"), ("note", "text")], &[&["1", "5", "n"], &["2", "9", "n"], &["4", "1", "n"]]);
        let key = KeyRule::FirstColumn("id".into());
        let diff = diff_results_by(&a, &b, &key);
        let t = TableDiff::new(&a, &b, &diff, &key);
        let tags: Vec<String> = t.columns.iter().map(DiffColumn::tag).collect();
        assert_eq!(tags, ["int4", "retyped int4 → int8", "removed · text", "added · text"]);
        assert_eq!((t.added, t.removed, t.changed, t.unchanged), (1, 1, 1, 1));
        assert_eq!(t.alignment, "Rows aligned by id (first column)");
        // No recorded key: the column the diff found is named.
        assert_eq!(alignment(&diff, &KeyRule::None), "Rows aligned by id");
        assert_eq!(t.shown(true).len(), 3);
        let changed = t.rows.iter().find(|r| r.state == RowState::Changed).unwrap();
        let qty = &t.columns[1];
        assert_eq!(t.cell(&a, &b, changed, qty), (Some("9"), Some(Some("6"))));
        assert_eq!(t.summary(), "1 row changed, 1 added, 1 removed; 3 column changes");
    }

    #[test]
    fn change_summaries() {
        assert_eq!(change_summary(3, 1, 0, 0), "3 rows changed, 1 added");
        assert_eq!(change_summary(0, 0, 1, 1), "1 row removed; 1 column change");
        assert_eq!(change_summary(0, 0, 0, 2), "Same rows; 2 column changes");
    }

    #[test]
    fn the_message_compare_says_what_changed() {
        let a = RunRecord { command: Some("UPDATE 412".into()), affected: Some(412), ..run(1, 120, true, Some(412)) };
        let mut b = run(2, 0, false, None);
        b.error = Some(jnana_db::history::RunError::parse("ERROR 42P01: relation \"orders\" does not exist"));
        let lines = message_compare(&a, &b, chrono::Local::now());
        assert_eq!(lines[0].change.as_deref(), Some("now fails"));
        assert_eq!(lines[1].a, "UPDATE 412");
        assert_eq!(lines[1].b, "ERROR 42P01: relation \"orders\" does not exist");
        assert_eq!((lines[2].a.as_str(), lines[2].b.as_str()), ("412", "none, the statement failed"));
        assert_eq!((lines[4].label, lines[4].b.as_str()), ("SQLSTATE", "42P01"));
    }

    #[test]
    fn trend_points_skip_non_numbers_and_run_oldest_first() {
        let (r1, r2, r3) = (run(1, 120, true, Some(1)), run(2, 60, true, Some(1)), run(3, 0, true, Some(1)));
        let pts = trend_points([
            (r3.id, r3.at, Some("1616".to_string())),
            (r1.id, r1.at, Some("1204".to_string())),
            (r2.id, r2.at, Some("n/a".to_string())),
        ]);
        assert_eq!(pts.iter().map(|p| p.value).collect::<Vec<_>>(), [1204.0, 1616.0]);
    }
}
