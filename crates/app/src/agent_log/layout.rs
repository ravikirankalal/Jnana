//! The list's shape: which lines the text filter keeps, the breaks, run
//! heads and folds between them, which code runs the user collapsed (a run
//! with a step waiting for the user never stays collapsed), which code run
//! each line belongs to, and ↑/↓ selection through the entries shown (steps
//! of a collapsed run are not shown, so selection skips them).
//!
//! Not here: building a line's row (the parent `agent_log.rs`), the data
//! types (`model.rs`), SQL wording (`sql_words.rs`).

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Local};

use super::{BREAK_SECS, FOLDED_TAIL, Line, MAX_STEPS, State};

/// Phase 21b: the Agent panel's text filter (it replaced the filter tabs).
/// `query` is lowercase and trimmed; a line matches when its words do (what
/// happened, its state, the word after it, why), or its SQL (`sql`).
pub fn matches_text(line: &Line, sql: Option<&str>, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    let row = &line.row;
    let state = row.state.as_ref().map(State::word);
    [Some(row.what.as_str()), state.as_deref(), row.state_label.as_deref(), row.also.as_deref(), Some(line.reason.as_str()), row.detail.reason.as_deref(), sql]
        .into_iter()
        .flatten()
        .any(|text| text.to_lowercase().contains(query))
}

/// "12 min later", "1 h later", "2 h 5 min later".
pub fn later(secs: i64) -> String {
    let min = secs / 60;
    match (min / 60, min % 60) {
        (0, m) => format!("{m} min later"),
        (h, 0) => format!("{h} h later"),
        (h, m) => format!("{h} h {m} min later"),
    }
}

/// What the list draws, in order. Flat: a code run is a quiet head with
/// its steps under it; no threads, no rails, no boxes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    /// "52 min later", on the hairline.
    Break(String),
    /// A code run's head, before its first step shown.
    Head(u64),
    /// "Steps 1 to N · Show N more": the first `n` steps of run `run` are
    /// folded.
    Fold { run: u64, n: usize },
    /// Entry `ix` of the record; `in_run`: a numbered step under its head.
    Entry { ix: usize, in_run: bool },
}

/// The list (the lines the text filter keeps): every row in order, a break after 10 quiet
/// minutes, each code run's head before its first step (`run_of` says a
/// line's run). A run of more than [`MAX_STEPS`] steps folds to its last
/// [`FOLDED_TAIL`] unless the user unfolded it, or a folded step is
/// selected or failed.
pub fn layout(lines: &[Line], run_of: impl Fn(&Line) -> Option<u64>, unfolded: &HashSet<u64>, selected: Option<usize>) -> Vec<Item> {
    layout_collapsed(lines, run_of, unfolded, selected, &HashSet::new())
}

/// The runs actually folded away: those the user collapsed, except any with
/// a step waiting for the user, which stays open (a prompt is never hidden
/// behind a fold; the head's strip and its chevron still show it).
pub fn effective_collapsed(lines: &[Line], run_of: impl Fn(&Line) -> Option<u64>, collapsed: &HashSet<u64>) -> HashSet<u64> {
    let mut out = collapsed.clone();
    for l in lines.iter().filter(|l| l.row.state == Some(State::Waiting)) {
        if let Some(run) = run_of(l) {
            out.remove(&run);
        }
    }
    out
}

/// A break between the rows kept from before this start (the first
/// `restored` entries) and those of it: "Jnana restarted", after the time
/// that passed when the list already says it.
pub fn mark_restart(items: &mut Vec<Item>, restored: usize) {
    let before = |i: &Item| matches!(i, Item::Entry { ix, .. } if *ix < restored);
    let after = |i: &Item| matches!(i, Item::Entry { ix, .. } if *ix >= restored);
    let Some(first) = items.iter().position(after).filter(|at| items[..*at].iter().any(before)) else { return };
    // Above the head of the run it opens, when it opens one.
    let mut at = first;
    while at > 0 && !matches!(items[at - 1], Item::Entry { .. }) {
        at -= 1;
    }
    match &mut items[at] {
        Item::Break(text) => text.push_str(" · Jnana restarted"),
        _ => items.insert(at, Item::Break("Jnana restarted".into())),
    }
}

/// [`layout`] with the runs the user collapsed: their head stays and their
/// steps (and fold) are not listed, so ↑/↓ never lands on a hidden step.
pub fn layout_collapsed(lines: &[Line], run_of: impl Fn(&Line) -> Option<u64>, unfolded: &HashSet<u64>, selected: Option<usize>, collapsed: &HashSet<u64>) -> Vec<Item> {
    let shown: Vec<&Line> = lines.iter().collect();
    let runs: Vec<Option<u64>> = shown.iter().map(|l| run_of(l)).collect();
    let collapsed = effective_collapsed(lines, &run_of, collapsed);
    // Each run's steps shown, in order, to fold the long ones.
    let mut hidden: HashSet<usize> = HashSet::new();
    let mut folds: std::collections::HashMap<usize, (u64, usize)> = std::collections::HashMap::new();
    let mut seen_runs: Vec<u64> = Vec::new();
    for r in runs.iter().flatten() {
        if !seen_runs.contains(r) {
            seen_runs.push(*r);
        }
    }
    for run in seen_runs {
        let steps: Vec<usize> = shown.iter().zip(&runs).filter(|(_, r)| **r == Some(run)).map(|(l, _)| l.ix).collect();
        if steps.len() <= MAX_STEPS || unfolded.contains(&run) {
            continue;
        }
        let n = steps.len() - FOLDED_TAIL;
        let keeps_open = steps[..n].iter().any(|ix| selected == Some(*ix) || shown.iter().any(|l| l.ix == *ix && matches!(l.row.state, Some(State::Failed))));
        if keeps_open {
            continue;
        }
        folds.insert(steps[0], (run, n));
        hidden.extend(steps[..n].iter().copied());
    }
    let mut out = Vec::new();
    let mut headed: HashSet<u64> = HashSet::new();
    let mut prev: Option<DateTime<Local>> = None;
    for (l, run) in shown.iter().zip(&runs) {
        if let Some(p) = prev {
            let quiet = l.at.signed_duration_since(p).num_seconds();
            if quiet >= BREAK_SECS {
                out.push(Item::Break(later(quiet)));
            }
        }
        prev = Some(l.at);
        if let Some(run) = run
            && headed.insert(*run)
        {
            out.push(Item::Head(*run));
        }
        // A collapsed run keeps its head only.
        if run.is_some_and(|r| collapsed.contains(&r)) {
            continue;
        }
        if let Some((run, n)) = folds.get(&l.ix) {
            out.push(Item::Fold { run: *run, n: *n });
        }
        if hidden.contains(&l.ix) {
            continue;
        }
        out.push(Item::Entry { ix: l.ix, in_run: run.is_some() });
    }
    out
}

/// Which code run each line belongs to, and its number in that run: a
/// line by its page step (`page_run`: the run and number of a page step),
/// and the write waiting on its card by the run's step that asked
/// (`waiting`: its line, run and number), since a waiting step has no
/// page step until it is answered (QA P20-4).
pub fn place_in_runs(lines: &[Line], mut page_run: impl FnMut(u32) -> Option<(u64, u32)>, extra: impl IntoIterator<Item = (usize, u64, u32)>) -> HashMap<usize, (u64, u32)> {
    let mut out: HashMap<usize, (u64, u32)> = lines.iter().filter_map(|l| Some((l.ix, page_run(l.step?)?))).collect();
    // Lines placed by their run's step, not a page step: the write waiting
    // on its card (QA P20-4), a read a code run made (QA build 5).
    for (ix, run, n) in extra {
        if lines.iter().any(|l| l.ix == ix) {
            out.entry(ix).or_insert((run, n));
        }
    }
    out
}

/// The entries the list shows, in order (↑↓ move through them).
pub fn entries(items: &[Item]) -> Vec<usize> {
    items
        .iter()
        .filter_map(|i| match i {
            Item::Entry { ix, .. } => Some(*ix),
            _ => None,
        })
        .collect()
}

/// ↑/↓ in the list: the entry before or after the selected one, staying at
/// the ends; with none selected, ↓ takes the first and ↑ the last.
pub fn step_selection(order: &[usize], selected: Option<usize>, down: bool) -> Option<usize> {
    if order.is_empty() {
        return None;
    }
    let at = selected.and_then(|s| order.iter().position(|ix| *ix == s));
    Some(match (at, down) {
        (None, true) => order[0],
        (None, false) => order[order.len() - 1],
        (Some(i), true) => order[(i + 1).min(order.len() - 1)],
        (Some(i), false) => order[i.saturating_sub(1)],
    })
}
