//! The run's one table (scenario by database, with the time each took), then
//! the failures, the slow answers and what could not be seen.
//!
//! Not here: how a result is reached (`ctx.rs`).

use std::collections::HashMap;
use std::fmt::Write as _;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cell {
    Passed,
    Failed,
    NotPossible,
}

impl Cell {
    fn words(self) -> &'static str {
        match self {
            Cell::Passed => "passed",
            Cell::Failed => "FAILED",
            Cell::NotPossible => "not possible",
        }
    }
}

pub struct Report {
    scenarios: Vec<String>,
    databases: Vec<String>,
    cells: HashMap<(String, String), (Cell, Duration)>,
    notes: Vec<String>,
    slow: Vec<String>,
    gaps: Vec<String>,
}

impl Report {
    pub fn new<'a>(scenarios: impl Iterator<Item = &'a str>, databases: impl Iterator<Item = &'a str>) -> Self {
        Self {
            scenarios: scenarios.map(str::to_string).collect(),
            databases: databases.map(str::to_string).collect(),
            cells: HashMap::new(),
            notes: Vec::new(),
            slow: Vec::new(),
            gaps: Vec::new(),
        }
    }

    pub fn set(&mut self, scenario: &str, database: &str, cell: Cell, took: Duration) {
        self.cells.insert((scenario.to_string(), database.to_string()), (cell, took));
    }

    pub fn note(&mut self, note: String) {
        self.notes.push(note);
    }

    pub fn slow(&mut self, what: String) {
        self.slow.push(what);
    }

    /// Kept once each: every database meets the same ones.
    pub fn gap(&mut self, what: String) {
        if !self.gaps.contains(&what) {
            self.gaps.push(what);
        }
    }

    pub fn failed(&self) -> bool {
        self.cells.values().any(|(cell, _)| *cell == Cell::Failed)
    }

    pub fn render(&self) -> String {
        let mut out = String::new();
        let _ = write!(out, "{:<10}", "scenario");
        for database in &self.databases {
            let _ = write!(out, " | {database:<20}");
        }
        out.push('\n');
        for scenario in &self.scenarios {
            let _ = write!(out, "{scenario:<10}");
            for database in &self.databases {
                let text = match self.cells.get(&(scenario.clone(), database.clone())) {
                    Some((cell, took)) => format!("{} {:.1}s", cell.words(), took.as_secs_f64()),
                    None => "not run".to_string(),
                };
                let _ = write!(out, " | {text:<20}");
            }
            out.push('\n');
        }
        for (title, lines) in [("", &self.notes), ("slow answers (over 100 ms)", &self.slow), ("not seen by the tools", &self.gaps)] {
            if lines.is_empty() {
                continue;
            }
            if !title.is_empty() {
                let _ = writeln!(out, "\n{title}:");
            }
            for line in lines {
                let _ = writeln!(out, "\n{line}");
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_has_every_pair_and_a_failure_fails_the_run() {
        let mut report = Report::new(["connect", "select"].into_iter(), ["pg", "maria"].into_iter());
        report.set("connect", "pg", Cell::Passed, Duration::from_millis(1200));
        assert!(!report.failed());
        report.set("select", "maria", Cell::Failed, Duration::ZERO);
        report.gap("x".into());
        report.gap("x".into());
        let text = report.render();
        assert!(report.failed() && text.contains("passed 1.2s") && text.contains("FAILED") && text.contains("not run"), "{text}");
        assert_eq!(text.matches("\nx\n").count(), 1, "{text}");
    }
}
