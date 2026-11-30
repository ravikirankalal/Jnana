//! Diagnostics on stderr.
//!
//! GPUI, sqlx and the Oracle driver report through the `log` facade (the
//! `tracing` events of the last two fall back to it), and jnana-db mirrors
//! failed statements there. Without a logger all of that is dropped, so one is
//! installed here.
//!
//! `JNANA_LOG` picks the level: `off`, `error`, `warn` (default), `info`,
//! `debug` or `trace`. Jnana's own crates and the database drivers log at that
//! level; other crates are capped at `info` below `trace`, which keeps `debug`
//! readable. Run the binary from a terminal to see the output:
//!
//! ```text
//! JNANA_LOG=debug RUST_BACKTRACE=1 target/debug/jnana
//! ```

use std::io::Write as _;

use log::{LevelFilter, Log, Metadata, Record};

/// Targets that log at the full requested level.
const OWN_TARGETS: [&str; 3] = ["jnana", "oracle_rs", "sqlx"];

struct StderrLogger {
    level: LevelFilter,
}

impl StderrLogger {
    fn limit_for(&self, target: &str) -> LevelFilter {
        let own = OWN_TARGETS.iter().any(|t| target.starts_with(t));
        if own || self.level == LevelFilter::Trace { self.level } else { self.level.min(LevelFilter::Info) }
    }
}

impl Log for StderrLogger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level() <= self.limit_for(metadata.target())
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let now = chrono::Local::now().format("%H:%M:%S%.3f");
        // A closed stderr (launched from Finder) is not an error worth reporting.
        let _ = writeln!(std::io::stderr().lock(), "{now} {:<5} {}: {}", record.level(), record.target(), record.args());
    }

    fn flush(&self) {}
}

fn parse_level(value: Option<&str>) -> LevelFilter {
    match value.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("off" | "none" | "0") => LevelFilter::Off,
        Some("error") => LevelFilter::Error,
        Some("info") => LevelFilter::Info,
        Some("debug") => LevelFilter::Debug,
        Some("trace") => LevelFilter::Trace,
        _ => LevelFilter::Warn,
    }
}

/// Installs the stderr logger. Call once, before anything can log.
pub fn init() {
    let level = parse_level(std::env::var("JNANA_LOG").ok().as_deref());
    if log::set_boxed_logger(Box::new(StderrLogger { level })).is_ok() {
        log::set_max_level(level);
    }
    log::info!(
        target: "jnana",
        "Jnana {} ({}) logging at {level} (JNANA_LOG=off|error|warn|info|debug|trace)",
        env!("CARGO_PKG_VERSION"),
        env!("JNANA_GIT_COMMIT")
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_from_env_value() {
        assert_eq!(parse_level(None), LevelFilter::Warn);
        assert_eq!(parse_level(Some("nonsense")), LevelFilter::Warn);
        assert_eq!(parse_level(Some(" DEBUG ")), LevelFilter::Debug);
        assert_eq!(parse_level(Some("off")), LevelFilter::Off);
        assert_eq!(parse_level(Some("trace")), LevelFilter::Trace);
    }

    #[test]
    fn other_crates_are_capped_at_info_below_trace() {
        let debug = StderrLogger { level: LevelFilter::Debug };
        assert_eq!(debug.limit_for("jnana::db"), LevelFilter::Debug);
        assert_eq!(debug.limit_for("oracle_rs::connection"), LevelFilter::Debug);
        assert_eq!(debug.limit_for("gpui::window"), LevelFilter::Info);

        let warn = StderrLogger { level: LevelFilter::Warn };
        assert_eq!(warn.limit_for("gpui::window"), LevelFilter::Warn);

        let trace = StderrLogger { level: LevelFilter::Trace };
        assert_eq!(trace.limit_for("gpui::window"), LevelFilter::Trace);
    }
}
