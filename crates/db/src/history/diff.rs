//! The diff of two results (the history tab's Compare).
//!
//! Columns are matched by name: added, removed, or retyped. Rows are matched
//! by a key column when there is one (a column both results have whose
//! values are all present and distinct in each, the first such in the new
//! result's order), so a row whose other cells changed is "changed".
//! Without a key, rows are aligned by a longest common subsequence of whole
//! rows (on the shared columns), and a run of removed rows directly followed
//! by as many added rows is paired as changed rows.

use std::collections::HashMap;

use crate::ResultSet;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ColumnDiff {
    /// In the new result only.
    pub added: Vec<String>,
    /// In the old result only.
    pub removed: Vec<String>,
    /// `(name, old type, new type)`.
    pub retyped: Vec<(String, String, String)>,
}

impl ColumnDiff {
    pub fn is_empty(&self) -> bool {
        self.added.is_empty() && self.removed.is_empty() && self.retyped.is_empty()
    }
}

/// One row of the diff, by row index in the old and new result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowChange {
    Same { old: usize, new: usize },
    Added { new: usize },
    Removed { old: usize },
    /// `cells`: the new result's columns (indexes) whose value differs. A
    /// column only in the new result never counts.
    Changed { old: usize, new: usize, cells: Vec<usize> },
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResultDiff {
    pub columns: ColumnDiff,
    /// In the new result's order, removed rows where they were.
    pub rows: Vec<RowChange>,
    pub added: usize,
    pub removed: usize,
    pub changed: usize,
    pub unchanged: usize,
    /// The column rows were matched by, when one was found.
    pub key_column: Option<String>,
}

impl ResultDiff {
    /// Same columns and rows.
    pub fn is_same(&self) -> bool {
        self.columns.is_empty() && self.added == 0 && self.removed == 0 && self.changed == 0
    }
}

/// The diff from `old` to `new`.
pub fn diff_results(old: &ResultSet, new: &ResultSet) -> ResultDiff {
    let mut columns = ColumnDiff::default();
    // (old index, new index) of the columns both have.
    let mut shared: Vec<(usize, usize)> = Vec::new();
    for (ni, nc) in new.columns.iter().enumerate() {
        match old.columns.iter().position(|oc| oc.name == nc.name) {
            Some(oi) => {
                shared.push((oi, ni));
                if old.columns[oi].type_name != nc.type_name {
                    columns.retyped.push((nc.name.clone(), old.columns[oi].type_name.clone(), nc.type_name.clone()));
                }
            }
            None => columns.added.push(nc.name.clone()),
        }
    }
    for oc in &old.columns {
        if !new.columns.iter().any(|nc| nc.name == oc.name) {
            columns.removed.push(oc.name.clone());
        }
    }

    let differing = |o: usize, n: usize| -> Vec<usize> {
        shared.iter().filter(|&&(oi, ni)| old.cell(o, oi) != new.cell(n, ni)).map(|&(_, ni)| ni).collect()
    };

    let mut diff = ResultDiff { columns, ..ResultDiff::default() };
    match key_column(old, new, &shared) {
        Some((ok, nk)) => {
            diff.key_column = Some(new.columns[nk].name.clone());
            let old_by_key: HashMap<&str, usize> =
                (0..old.row_count()).filter_map(|r| old.cell(r, ok).map(|v| (v, r))).collect();
            let mut matched = vec![false; old.row_count()];
            for n in 0..new.row_count() {
                let key = new.cell(n, nk).unwrap_or_default();
                match old_by_key.get(key) {
                    Some(&o) => {
                        matched[o] = true;
                        let cells = differing(o, n);
                        diff.rows.push(if cells.is_empty() { RowChange::Same { old: o, new: n } } else { RowChange::Changed { old: o, new: n, cells } });
                    }
                    None => diff.rows.push(RowChange::Added { new: n }),
                }
            }
            // Removed rows go after the new row that followed them in the old result.
            let mut out = Vec::with_capacity(diff.rows.len());
            let mut next_old = 0;
            let pending_removed = |upto: usize, out: &mut Vec<RowChange>, next_old: &mut usize| {
                while *next_old < upto {
                    if !matched[*next_old] {
                        out.push(RowChange::Removed { old: *next_old });
                    }
                    *next_old += 1;
                }
            };
            for change in std::mem::take(&mut diff.rows) {
                if let RowChange::Same { old: o, .. } | RowChange::Changed { old: o, .. } = change
                    && o >= next_old
                {
                    pending_removed(o, &mut out, &mut next_old);
                }
                out.push(change);
            }
            pending_removed(old.row_count(), &mut out, &mut next_old);
            diff.rows = out;
        }
        None => {
            let ops = lcs_align(old, new, &shared);
            let mut i = 0;
            while i < ops.len() {
                match ops[i] {
                    Op::Same(o, n) => {
                        diff.rows.push(RowChange::Same { old: o, new: n });
                        i += 1;
                    }
                    _ => {
                        // A block of removals and additions: pair them up.
                        let start = i;
                        while i < ops.len() && !matches!(ops[i], Op::Same(..)) {
                            i += 1;
                        }
                        let removed: Vec<usize> = ops[start..i].iter().filter_map(|op| if let Op::Removed(o) = op { Some(*o) } else { None }).collect();
                        let added: Vec<usize> = ops[start..i].iter().filter_map(|op| if let Op::Added(n) = op { Some(*n) } else { None }).collect();
                        let paired = removed.len().min(added.len());
                        for k in 0..paired {
                            let cells = differing(removed[k], added[k]);
                            diff.rows.push(RowChange::Changed { old: removed[k], new: added[k], cells });
                        }
                        for &o in &removed[paired..] {
                            diff.rows.push(RowChange::Removed { old: o });
                        }
                        for &n in &added[paired..] {
                            diff.rows.push(RowChange::Added { new: n });
                        }
                    }
                }
            }
        }
    }
    for r in &diff.rows {
        match r {
            RowChange::Same { .. } => diff.unchanged += 1,
            RowChange::Added { .. } => diff.added += 1,
            RowChange::Removed { .. } => diff.removed += 1,
            RowChange::Changed { .. } => diff.changed += 1,
        }
    }
    diff
}

/// A shared column whose values are all non-null and distinct in both.
fn key_column(old: &ResultSet, new: &ResultSet, shared: &[(usize, usize)]) -> Option<(usize, usize)> {
    let unique = |rs: &ResultSet, col: usize| {
        let mut seen = std::collections::HashSet::with_capacity(rs.row_count());
        (0..rs.row_count()).all(|r| rs.cell(r, col).is_some_and(|v| seen.insert(v)))
    };
    if old.row_count() == 0 || new.row_count() == 0 {
        return None;
    }
    // Only worth it when some other column can differ.
    if shared.len() < 2 {
        return None;
    }
    shared.iter().copied().find(|&(oi, ni)| unique(old, oi) && unique(new, ni))
}

#[derive(Debug, Clone, Copy)]
enum Op {
    Same(usize, usize),
    Removed(usize),
    Added(usize),
}

/// Aligns rows by a longest common subsequence of rows equal on the shared
/// columns. Results are small (the per-result limit), so the table is too.
fn lcs_align(old: &ResultSet, new: &ResultSet, shared: &[(usize, usize)]) -> Vec<Op> {
    let (m, n) = (old.row_count(), new.row_count());
    let eq = |o: usize, nn: usize| shared.iter().all(|&(oi, ni)| old.cell(o, oi) == new.cell(nn, ni));
    let mut t = vec![0u32; (m + 1) * (n + 1)];
    let w = n + 1;
    for i in (0..m).rev() {
        for j in (0..n).rev() {
            t[i * w + j] = if eq(i, j) { t[(i + 1) * w + j + 1] + 1 } else { t[(i + 1) * w + j].max(t[i * w + j + 1]) };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut ops = Vec::with_capacity(m + n);
    while i < m && j < n {
        if eq(i, j) {
            ops.push(Op::Same(i, j));
            i += 1;
            j += 1;
        } else if t[(i + 1) * w + j] >= t[i * w + j + 1] {
            ops.push(Op::Removed(i));
            i += 1;
        } else {
            ops.push(Op::Added(j));
            j += 1;
        }
    }
    ops.extend((i..m).map(Op::Removed));
    ops.extend((j..n).map(Op::Added));
    ops
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Column;

    fn rs(cols: &[(&str, &str)], rows: &[&[Option<&str>]]) -> ResultSet {
        ResultSet {
            columns: cols.iter().map(|(n, t)| Column::new(*n, *t)).collect(),
            cells: rows.iter().flat_map(|r| r.iter().map(|c| c.map(Into::into))).collect(),
            truncated: false,
        }
    }

    #[test]
    fn keyed_rows_added_removed_changed() {
        let old = rs(&[("id", "INT4"), ("name", "TEXT")], &[&[Some("1"), Some("a")], &[Some("2"), Some("b")], &[Some("3"), Some("c")]]);
        let new = rs(&[("id", "INT4"), ("name", "TEXT")], &[&[Some("1"), Some("a")], &[Some("3"), Some("C")], &[Some("4"), Some("d")]]);
        let d = diff_results(&old, &new);
        assert_eq!(d.key_column.as_deref(), Some("id"));
        assert_eq!((d.unchanged, d.changed, d.added, d.removed), (1, 1, 1, 1));
        assert!(d.rows.contains(&RowChange::Changed { old: 2, new: 1, cells: vec![1] }));
        assert!(d.rows.contains(&RowChange::Removed { old: 1 }));
        assert!(d.columns.is_empty());
        assert!(!d.is_same());
    }

    #[test]
    fn unkeyed_rows_align_by_lcs() {
        let old = rs(&[("status", "TEXT"), ("n", "INT8")], &[&[Some("new"), Some("3")], &[Some("paid"), Some("5")], &[Some("paid"), Some("5")]]);
        let new = rs(&[("status", "TEXT"), ("n", "INT8")], &[&[Some("new"), Some("4")], &[Some("paid"), Some("5")], &[Some("paid"), Some("5")]]);
        let d = diff_results(&old, &new);
        assert_eq!(d.key_column, None, "status repeats, n repeats");
        assert_eq!((d.unchanged, d.changed, d.added, d.removed), (2, 1, 0, 0));
        assert_eq!(d.rows[0], RowChange::Changed { old: 0, new: 0, cells: vec![1] });
    }

    #[test]
    fn column_changes() {
        let old = rs(&[("id", "INT4"), ("gone", "TEXT"), ("v", "INT4")], &[&[Some("1"), None, Some("2")]]);
        let new = rs(&[("id", "INT4"), ("v", "INT8"), ("extra", "TEXT")], &[&[Some("1"), Some("2"), Some("x")]]);
        let d = diff_results(&old, &new);
        assert_eq!(d.columns.added, ["extra"]);
        assert_eq!(d.columns.removed, ["gone"]);
        assert_eq!(d.columns.retyped, [("v".to_string(), "INT4".to_string(), "INT8".to_string())]);
        assert_eq!(d.unchanged, 1, "shared columns are equal");
    }

    #[test]
    fn identical_and_empty() {
        let a = rs(&[("x", "TEXT")], &[&[Some("1")], &[None]]);
        assert!(diff_results(&a, &a).is_same());
        let empty = rs(&[("x", "TEXT")], &[]);
        let d = diff_results(&empty, &a);
        assert_eq!(d.added, 2);
        let d = diff_results(&a, &empty);
        assert_eq!(d.removed, 2);
    }
}
