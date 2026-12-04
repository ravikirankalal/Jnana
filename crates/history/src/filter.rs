//! The timeline's filters (Source, Time, Outcome) and the store filter they
//! make. Pure: "Today" and "Last 7 days" are computed from the `now` given.

use chrono::{DateTime, Days, Local, NaiveDate, TimeZone as _};
use jnana_db::history::{RunFilter, SourceKind, StatusFilter};

use crate::text::{date_label, range_label};

/// The Time filter.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TimeRange {
    #[default]
    All,
    Today,
    Last7Days,
    /// Both days included.
    Between(NaiveDate, NaiveDate),
}

impl TimeRange {
    /// The menu's fixed choices; "Between dates…" follows them.
    pub const PRESETS: [TimeRange; 3] = [TimeRange::All, TimeRange::Today, TimeRange::Last7Days];

    /// The menu item and the chip's value.
    pub fn label(self, now: DateTime<Local>) -> String {
        match self {
            TimeRange::All => "All time".into(),
            TimeRange::Today => "Today".into(),
            TimeRange::Last7Days => "Last 7 days".into(),
            TimeRange::Between(a, b) if a == b => date_label(a, now.date_naive()),
            TimeRange::Between(a, b) => range_label(start_of(a), start_of(b), now),
        }
    }

    /// `[since, until)` for the store.
    pub fn bounds(self, now: DateTime<Local>) -> (Option<DateTime<Local>>, Option<DateTime<Local>>) {
        let today = now.date_naive();
        match self {
            TimeRange::All => (None, None),
            TimeRange::Today => (Some(start_of(today)), None),
            TimeRange::Last7Days => (Some(start_of(today.checked_sub_days(Days::new(6)).unwrap_or(today))), None),
            TimeRange::Between(a, b) => {
                let (a, b) = (a.min(b), a.max(b));
                (Some(start_of(a)), b.checked_add_days(Days::new(1)).map(start_of))
            }
        }
    }
}

/// Local midnight at the start of `day` (the first valid instant on a day
/// that skips midnight).
fn start_of(day: NaiveDate) -> DateTime<Local> {
    let midnight = day.and_hms_opt(0, 0, 0).expect("midnight");
    Local.from_local_datetime(&midnight).earliest().unwrap_or_else(|| Local.from_utc_datetime(&midnight))
}

/// The Outcome filter's choices, in menu order.
pub const OUTCOMES: [StatusFilter; 3] = [StatusFilter::All, StatusFilter::Ok, StatusFilter::Error];

pub fn outcome_label(status: StatusFilter) -> &'static str {
    match status {
        StatusFilter::All => "All",
        StatusFilter::Ok => "Ok",
        StatusFilter::Error => "Error",
    }
}

/// What the timeline shows. The default shows every run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Filters {
    /// `None`: every source. Kept in [`SourceKind::ALL`]'s order.
    pub sources: Option<Vec<SourceKind>>,
    pub time: TimeRange,
    pub outcome: StatusFilter,
}

impl Filters {
    /// Whether any filter hides runs.
    pub fn is_filtered(&self) -> bool {
        self.sources.is_some() || self.time != TimeRange::All || self.outcome != StatusFilter::All
    }

    pub fn shows_source(&self, kind: SourceKind) -> bool {
        self.sources.as_ref().is_none_or(|s| s.contains(&kind))
    }

    /// Turns `kind` on or off among `offered` (the sources the menu lists).
    /// Every offered source on again is "All".
    pub fn toggle_source(&mut self, kind: SourceKind, offered: &[SourceKind]) {
        let mut set: Vec<SourceKind> = match &self.sources {
            Some(s) => s.clone(),
            None => offered.to_vec(),
        };
        if set.contains(&kind) {
            set.retain(|k| *k != kind);
        } else {
            set.push(kind);
        }
        set.sort_by_key(|k| SourceKind::ALL.iter().position(|x| x == k));
        self.sources = if offered.iter().all(|k| set.contains(k)) { None } else { Some(set) };
    }

    /// The Source chip's value: "All", or "3 of 5".
    pub fn source_chip(&self, offered: &[SourceKind]) -> String {
        match &self.sources {
            None => "All".into(),
            Some(set) => format!("{} of {}", offered.iter().filter(|k| set.contains(k)).count(), offered.len()),
        }
    }

    /// The store filter for these choices at `now`.
    pub fn run_filter(&self, now: DateTime<Local>) -> RunFilter {
        let (since, until) = self.time.bounds(now);
        RunFilter { sources: self.sources.clone(), since, until, status: self.outcome }
    }
}

/// The sources the Source menu lists: the five places a run starts, and
/// Unknown only when some run (imported from before phase 7) has it.
pub fn offered_sources(unknown_runs: u64) -> Vec<SourceKind> {
    SourceKind::ALL.into_iter().filter(|k| *k != SourceKind::Unknown || unknown_runs > 0).collect()
}

#[cfg(test)]
mod tests {
    use chrono::Timelike as _;

    use super::*;

    fn now() -> DateTime<Local> {
        Local.with_ymd_and_hms(2026, 12, 4, 15, 30, 0).unwrap()
    }

    #[test]
    fn the_default_shows_everything() {
        let f = Filters::default();
        assert!(!f.is_filtered());
        assert_eq!(f.run_filter(now()), RunFilter::default());
    }

    #[test]
    fn today_and_the_last_seven_days_start_at_midnight() {
        let (since, until) = TimeRange::Today.bounds(now());
        let since = since.unwrap();
        assert_eq!((since.date_naive(), since.hour(), since.minute()), (now().date_naive(), 0, 0));
        assert_eq!(until, None);
        let (since, _) = TimeRange::Last7Days.bounds(now());
        assert_eq!(since.unwrap().date_naive(), NaiveDate::from_ymd_opt(2026, 11, 28).unwrap());
    }

    #[test]
    fn between_dates_includes_both_days() {
        let a = NaiveDate::from_ymd_opt(2026, 12, 2).unwrap();
        let b = NaiveDate::from_ymd_opt(2026, 12, 3).unwrap();
        let (since, until) = TimeRange::Between(b, a).bounds(now());
        assert_eq!(since.unwrap().date_naive(), a);
        assert_eq!(until.unwrap().date_naive(), NaiveDate::from_ymd_opt(2026, 12, 4).unwrap());
        assert_eq!(TimeRange::Between(a, b).label(now()), "2 Dec – 3 Dec");
        assert_eq!(TimeRange::Between(a, a).label(now()), "2 Dec");
    }

    #[test]
    fn sources_toggle_off_then_back_to_all() {
        let offered = offered_sources(0);
        assert_eq!(offered.len(), 5);
        let mut f = Filters::default();
        f.toggle_source(SourceKind::Terminal, &offered);
        assert!(!f.shows_source(SourceKind::Terminal));
        assert!(f.shows_source(SourceKind::File));
        assert_eq!(f.source_chip(&offered), "4 of 5");
        assert_eq!(f.run_filter(now()).sources.map(|s| s.len()), Some(4));
        f.toggle_source(SourceKind::Terminal, &offered);
        assert_eq!(f.sources, None);
        assert_eq!(f.source_chip(&offered), "All");
    }

    #[test]
    fn unknown_is_offered_only_when_runs_have_it() {
        assert!(!offered_sources(0).contains(&SourceKind::Unknown));
        assert!(offered_sources(3).contains(&SourceKind::Unknown));
    }
}
