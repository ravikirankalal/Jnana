//! The benchmark's table: each number's median and worst over every sample,
//! and how far the runs' medians are apart, one line a case.
//!
//! Not here: taking the numbers (`main.rs`).

use std::sync::Once;

/// The columns, in print order.
#[derive(Clone, Copy)]
pub enum Col {
    Held,
    Rounded,
    Allocs,
    Resident,
    Arrive,
    AddQuery,
    AddTerminal,
    Open,
    Activity,
    ScrollGrid,
    ScrollTerminal,
    Sort,
    Find,
    Close,
    Freed,
    Left,
}

const NAMES: [&str; 16] = [
    "held_MB", "held16_MB", "allocs_k", "rss_MB", "arrive_ms", "add_q_ms", "add_t_ms", "open_ms", "activity_ms",
    "scrl_grid_ms", "scrl_term_ms", "sort_ms", "find_ms", "close_ms", "freed_tab_MB", "left_MB",
];
const WIDTH: usize = 22;

#[derive(Default)]
pub struct Report {
    /// Column, then run, then sample.
    samples: [Vec<Vec<f64>>; NAMES.len()],
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    values.get(values.len() / 2).copied().unwrap_or(f64::NAN)
}

impl Report {
    pub fn add(&mut self, col: Col, run: usize, value: f64) {
        let runs = &mut self.samples[col as usize];
        if runs.len() <= run {
            runs.resize_with(run + 1, Vec::new);
        }
        runs[run].push(value);
    }

    /// `median/worst ±spread%`, the spread being the runs' medians' range
    /// over the median.
    fn cell(runs: &[Vec<f64>]) -> String {
        let all: Vec<f64> = runs.iter().flatten().copied().collect();
        if all.is_empty() {
            return "-".into();
        }
        let worst = all.iter().copied().fold(f64::MIN, f64::max);
        let mid = median(all);
        let medians: Vec<f64> = runs.iter().filter(|r| !r.is_empty()).map(|r| median(r.clone())).collect();
        let low = medians.iter().copied().fold(f64::MAX, f64::min);
        let high = medians.iter().copied().fold(f64::MIN, f64::max);
        let spread = if mid.abs() > f64::EPSILON { (high - low) / mid.abs() * 100. } else { 0. };
        format!("{mid:.2}/{worst:.2} ±{spread:.0}%")
    }

    pub fn print(&self, case: &str, runs: usize) {
        static HEADER: Once = Once::new();
        HEADER.call_once(|| {
            let columns: String = NAMES.iter().map(|n| format!(" | {n:>WIDTH$}")).collect();
            println!("\nBENCH {:<22} | runs{columns}", "case (median/worst ±)");
        });
        let cells: String = self.samples.iter().map(|s| format!(" | {:>WIDTH$}", Self::cell(s))).collect();
        println!("\nBENCH {case:<22} | {runs:>4}{cells}");
    }
}
