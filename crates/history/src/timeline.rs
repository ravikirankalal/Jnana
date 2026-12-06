//! The timeline's rows: runs newest first, consecutive runs with the same
//! kept result folded into a group ("Same result as 37 runs, 2 Dec – 4
//! Dec"), a change line where the result changed, Keep results markers, and
//! day headers between ungrouped runs. Pure: the tab hands it what it loaded.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Local};
use jnana_db::history::{HistoryRunId, RunRecord, group_runs};

use crate::text;

/// Runs a long group shows before "Show N more runs" (then its oldest run).
const GROUP_HEAD: usize = 4;

/// One row of the timeline.
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    /// "Today", "2 Dec": before ungrouped runs of a new day.
    Day(String),
    /// A group's header. `id` is its newest run, which names the group.
    Group { id: HistoryRunId, label: String, sub: String, open: bool },
    /// The run at `index` of the listing; `nested` inside an open group.
    Run { index: usize, nested: bool },
    /// "Show N more runs" inside an open group.
    More { group: HistoryRunId, hidden: usize },
    /// Where the result changed, between an older and a newer run.
    Change { older: HistoryRunId, newer: HistoryRunId, text: String },
    /// "Keep results turned off for shop-prod · 1 Dec, 10:14".
    Marker(String),
    /// The query's import, its oldest entry: "From DBeaver script
    /// refund_audit.sql, line 12 · 3 Oct".
    Imported(String),
}

/// A change line: the result of `newer` against the run before it with a
/// kept result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeLine {
    pub older: HistoryRunId,
    pub newer: HistoryRunId,
    pub text: String,
}

/// A marker at a time ("Keep results turned off …").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Marker {
    pub at: DateTime<Local>,
    pub text: String,
}

/// What the timeline is built from.
#[derive(Debug)]
pub struct Inputs<'a> {
    /// Newest first.
    pub runs: &'a [RunRecord],
    /// Total runs per group where the listing holds only part of it (the
    /// last group of a page): keyed by the group's newest run.
    pub streaks: HashMap<HistoryRunId, (u64, DateTime<Local>, DateTime<Local>)>,
    /// Groups opened or closed by hand (by their newest run).
    pub toggled: &'a HashMap<HistoryRunId, bool>,
    /// Groups whose every run shows ("Show N more runs" pressed).
    pub show_all: &'a HashSet<HistoryRunId>,
    /// Runs that open their group (the selection, A and B).
    pub reveal: &'a [HistoryRunId],
    /// Change lines, by their newer run.
    pub changes: &'a HashMap<HistoryRunId, ChangeLine>,
    /// Newest first or any order.
    pub markers: &'a [Marker],
    /// A cell query's value per run (`History::cell_series`).
    pub cells: &'a HashMap<HistoryRunId, Option<String>>,
    /// A filter hides runs: change lines, markers and "Show more" hide too,
    /// since they speak of runs that may not show.
    pub filtered: bool,
    /// The import's row, last (the tab passes it once the oldest run is
    /// read and the filters show it).
    pub imported: Option<String>,
}

/// The newest run of each group of more than one run, and the group's
/// runs: what "Same result as …" folds.
pub fn groups(runs: &[RunRecord]) -> Vec<std::ops::Range<usize>> {
    group_runs(runs).into_iter().map(|g| g.runs).collect()
}

pub fn build(input: &Inputs, now: DateTime<Local>) -> Vec<Item> {
    let runs = input.runs;
    let mut items = Vec::new();
    let mut markers: Vec<&Marker> = if input.filtered { Vec::new() } else { input.markers.iter().collect() };
    markers.sort_by(|a, b| b.at.cmp(&a.at));
    let mut markers = markers.into_iter().peekable();
    // The day the timeline last named: by a day header, or by a group (its
    // oldest run's day, which its label ends with). A top-level run of
    // another day gets a header, so no run sits under another day's.
    let mut shown_day: Option<chrono::NaiveDate> = None;

    for range in groups(runs) {
        let newest = &runs[range.start];
        let oldest = &runs[range.end - 1];
        // Markers newer than this block go first.
        while let Some(m) = markers.next_if(|m| m.at > newest.at) {
            items.push(Item::Marker(m.text.clone()));
        }
        if range.len() == 1 {
            let day = newest.at.date_naive();
            if shown_day != Some(day) {
                items.push(Item::Day(text::day_label(newest.at, now)));
                shown_day = Some(day);
            }
            items.push(Item::Run { index: range.start, nested: false });
        } else {
            let id = newest.id;
            let (count, from, to) = input.streaks.get(&id).copied().unwrap_or((range.len() as u64, oldest.at, newest.at));
            let revealed = runs[range.clone()].iter().any(|r| input.reveal.contains(&r.id));
            let open = input.toggled.get(&id).copied().unwrap_or(revealed);
            let sub = text::group_sub(newest, input.cells.get(&id));
            items.push(Item::Group { id, label: text::group_label(count, from, to, now), sub, open });
            if open {
                let n = range.len();
                if n <= GROUP_HEAD + 1 || input.show_all.contains(&id) {
                    items.extend(range.clone().map(|index| Item::Run { index, nested: true }));
                } else {
                    items.extend((range.start..range.start + GROUP_HEAD).map(|index| Item::Run { index, nested: true }));
                    let hidden = n - GROUP_HEAD - 1;
                    // A revealed run among the hidden ones shows anyway.
                    let shown_hidden: Vec<usize> =
                        (range.start + GROUP_HEAD..range.end - 1).filter(|&i| input.reveal.contains(&runs[i].id)).collect();
                    if !input.filtered {
                        items.push(Item::More { group: id, hidden: hidden - shown_hidden.len() });
                    }
                    items.extend(shown_hidden.into_iter().map(|index| Item::Run { index, nested: true }));
                    items.push(Item::Run { index: range.end - 1, nested: true });
                }
            }
            shown_day = Some(oldest.at.date_naive());
        }
        if !input.filtered
            && let Some(change) = input.changes.get(&oldest.id)
        {
            items.push(Item::Change { older: change.older, newer: change.newer, text: change.text.clone() });
        }
    }
    items.extend(markers.map(|m| Item::Marker(m.text.clone())));
    items.extend(input.imported.clone().map(Item::Imported));
    items
}

/// Pairs of (older, newer) runs whose kept results differ, for the change
/// lines: each run that starts a new result against the next older run with
/// a kept result. Runs without one (errors, writes) are skipped over.
pub fn change_pairs(runs: &[RunRecord]) -> Vec<(HistoryRunId, HistoryRunId, jnana_db::history::ResultId, jnana_db::history::ResultId)> {
    let kept: Vec<(&RunRecord, jnana_db::history::ResultId)> = runs.iter().filter_map(|r| r.result.result().map(|id| (r, id))).collect();
    kept.windows(2)
        .filter(|w| w[0].1 != w[1].1)
        .map(|w| (w[1].0.id, w[0].0.id, w[1].1, w[0].1))
        .collect()
}

/// The listing indexes of the runs the timeline shows, in order (for ↑ ↓).
pub fn visible_runs(items: &[Item]) -> Vec<usize> {
    items.iter().filter_map(|i| if let Item::Run { index, .. } = i { Some(*index) } else { None }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::{kept, now, run};

    fn inputs<'a>(
        runs: &'a [RunRecord],
        toggled: &'a HashMap<HistoryRunId, bool>,
        show_all: &'a HashSet<HistoryRunId>,
        changes: &'a HashMap<HistoryRunId, ChangeLine>,
    ) -> Inputs<'a> {
        let cells: &'a HashMap<HistoryRunId, Option<String>> = Box::leak(Box::default());
        Inputs { runs, streaks: HashMap::new(), toggled, show_all, reveal: &[], changes, markers: &[], cells, filtered: false, imported: None }
    }

    #[test]
    fn the_import_is_the_oldest_row() {
        let runs = vec![run(2, 10, true, Some(5))];
        let (t, s, c) = (HashMap::new(), HashSet::new(), HashMap::new());
        let row = "From DBeaver script refund_audit.sql, line 12 · 3 Oct".to_string();
        let items = build(&Inputs { imported: Some(row.clone()), ..inputs(&runs, &t, &s, &c) }, now());
        assert_eq!(items.last(), Some(&Item::Imported(row.clone())));
        // With no runs, it is the only row.
        let items = build(&Inputs { imported: Some(row.clone()), ..inputs(&[], &t, &s, &c) }, now());
        assert_eq!(items, vec![Item::Imported(row)]);
    }

    #[test]
    fn same_results_fold_into_a_closed_group() {
        let runs = vec![kept(3, 10, 7), kept(2, 20, 7), kept(1, 30, 7)];
        let (t, s, c) = (HashMap::new(), HashSet::new(), HashMap::new());
        let items = build(&inputs(&runs, &t, &s, &c), now());
        assert_eq!(items.len(), 1);
        let Item::Group { label, sub, open, id } = &items[0] else { panic!("{items:?}") };
        assert_eq!(label, "Same result as 3 runs, Today");
        assert_eq!(sub, "5 rows · kept once");
        assert!(!open);
        assert_eq!(*id, HistoryRunId(3));
    }

    #[test]
    fn the_selected_run_opens_its_group() {
        let runs = vec![kept(3, 10, 7), kept(2, 20, 7)];
        let (t, s, c) = (HashMap::new(), HashSet::new(), HashMap::new());
        let reveal = [HistoryRunId(2)];
        let items = build(&Inputs { reveal: &reveal, ..inputs(&runs, &t, &s, &c) }, now());
        assert_eq!(visible_runs(&items), [0, 1]);
        // Closed by hand, it stays closed.
        let t = HashMap::from([(HistoryRunId(3), false)]);
        let items = build(&Inputs { reveal: &reveal, ..inputs(&runs, &t, &s, &c) }, now());
        assert!(visible_runs(&items).is_empty());
    }

    #[test]
    fn a_long_group_shows_its_head_more_and_its_oldest_run() {
        let runs: Vec<RunRecord> = (0..10).map(|i| kept(100 - i, i * 5, 7)).collect();
        let t = HashMap::from([(HistoryRunId(100), true)]);
        let (s, c) = (HashSet::new(), HashMap::new());
        let items = build(&inputs(&runs, &t, &s, &c), now());
        assert_eq!(visible_runs(&items), [0, 1, 2, 3, 9]);
        assert!(items.contains(&Item::More { group: HistoryRunId(100), hidden: 5 }));
        let s = HashSet::from([HistoryRunId(100)]);
        let items = build(&inputs(&runs, &t, &s, &c), now());
        assert_eq!(visible_runs(&items).len(), 10);
    }

    #[test]
    fn day_headers_go_between_ungrouped_runs_of_new_days() {
        // Today, today, yesterday (24 h back from 15:00).
        let runs = vec![run(3, 10, true, None), run(2, 60, true, None), run(1, 24 * 60, true, None)];
        let (t, s, c) = (HashMap::new(), HashSet::new(), HashMap::new());
        let items = build(&inputs(&runs, &t, &s, &c), now());
        assert_eq!(
            items,
            [
                Item::Day("Today".into()),
                Item::Run { index: 0, nested: false },
                Item::Run { index: 1, nested: false },
                Item::Day("Yesterday".into()),
                Item::Run { index: 2, nested: false },
            ]
        );
    }

    #[test]
    fn a_run_of_another_day_after_a_group_or_change_line_gets_its_header() {
        // Today: a run, a group of two, then a change line; then a run from
        // yesterday (the shots' case: it sat under "Today").
        let runs = vec![kept(5, 10, 9), kept(4, 20, 8), kept(3, 30, 8), kept(1, 24 * 60, 7)];
        let changes = HashMap::from([
            (HistoryRunId(5), ChangeLine { older: HistoryRunId(4), newer: HistoryRunId(5), text: "2 changed".into() }),
            (HistoryRunId(3), ChangeLine { older: HistoryRunId(1), newer: HistoryRunId(3), text: "1 changed".into() }),
        ]);
        let (t, s) = (HashMap::new(), HashSet::new());
        let items = build(&inputs(&runs, &t, &s, &changes), now());
        assert_eq!(items[0], Item::Day("Today".into()));
        let yesterday = items.iter().position(|i| *i == Item::Run { index: 3, nested: false }).unwrap();
        assert_eq!(items[yesterday - 1], Item::Day("Yesterday".into()), "{items:?}");
        assert_eq!(items.iter().filter(|i| matches!(i, Item::Day(_))).count(), 2);
    }

    #[test]
    fn change_lines_follow_the_newer_block_and_skip_runs_without_results() {
        // Newest first: two runs of result 8, an error, a run of result 7.
        let runs = vec![kept(4, 10, 8), kept(3, 20, 8), run(2, 30, false, None), kept(1, 40, 7)];
        let pairs = change_pairs(&runs);
        assert_eq!(pairs.len(), 1);
        let (older, newer, ..) = pairs[0];
        assert_eq!((older, newer), (HistoryRunId(1), HistoryRunId(3)));
        let changes = HashMap::from([(newer, ChangeLine { older, newer, text: "3 rows changed, 1 added".into() })]);
        let (t, s) = (HashMap::new(), HashSet::new());
        let items = build(&inputs(&runs, &t, &s, &changes), now());
        assert!(matches!(items[0], Item::Group { .. }));
        assert_eq!(items[1], Item::Change { older, newer, text: "3 rows changed, 1 added".into() });
        // After a change line, no day header.
        assert_eq!(items[2], Item::Run { index: 2, nested: false });
        // Filtered: no change lines.
        let items = build(&Inputs { filtered: true, ..inputs(&runs, &t, &s, &changes) }, now());
        assert!(!items.iter().any(|i| matches!(i, Item::Change { .. })));
    }

    #[test]
    fn markers_sit_at_their_time() {
        let runs = vec![run(2, 10, true, None), run(1, 120, true, None)];
        let markers = [Marker { at: now() - chrono::Duration::minutes(60), text: "Keep results turned off for shop".into() }];
        let (t, s, c) = (HashMap::new(), HashSet::new(), HashMap::new());
        let items = build(&Inputs { markers: &markers, ..inputs(&runs, &t, &s, &c) }, now());
        let at = items.iter().position(|i| matches!(i, Item::Marker(_))).unwrap();
        let second = items.iter().position(|i| *i == Item::Run { index: 1, nested: false }).unwrap();
        assert!(at < second);
    }
}
