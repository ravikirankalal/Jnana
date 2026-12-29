//! What a scenario works with: named steps with a time limit on every call,
//! the app's answer to a trivial call measured between them, waits on
//! conditions, and the failure told in full. It also runs one database's
//! scenarios from fixtures to quit.
//!
//! Not here: the scenarios themselves (`scenarios.rs`).

use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tokio::runtime::Runtime;

use crate::app::{App, CallError, POLL};
use crate::databases::{Database, Side, engine_word};
use crate::dialect::Dialect;
use crate::report::{Cell, Report};
use crate::scenarios::Scenario;
use crate::shots::Shots;

/// Longest any one call may take to answer.
const CALL_LIMIT: Duration = Duration::from_secs(60);
/// Longest a condition is waited for.
const WAIT_LIMIT: Duration = Duration::from_secs(30);
/// The trivial call: listed when slower than this, failed over the next.
const SLOW: Duration = Duration::from_millis(100);
const HUNG: Duration = Duration::from_secs(2);

pub enum Stop {
    Failed { expected: String, got: String },
    /// The tools can't do or see it, or this database has no such thing.
    NotPossible(String),
}

pub type Step<T = ()> = Result<T, Stop>;

pub fn failed(expected: impl Into<String>, got: impl Into<String>) -> Stop {
    Stop::Failed { expected: expected.into(), got: got.into() }
}

/// Fails unless `ok`.
pub fn expect(ok: bool, expected: &str, got: impl std::fmt::Display) -> Step {
    if ok { Ok(()) } else { Err(failed(expected, got.to_string())) }
}

pub struct Ctx<'a> {
    app: &'a mut App,
    pub db: &'a Database,
    pub dialect: &'a Dialect,
    /// The app's id of this database's connection, once made.
    pub connection: Option<String>,
    step: String,
    slow: Vec<String>,
    gaps: Vec<String>,
    shots: &'a mut Shots,
    pictured: Vec<String>,
    notes: Vec<String>,
    /// Our own session: to read what the server holds, and to end the app's.
    pub side: &'a Side<'a>,
    pub options: &'a Options,
}

/// What a run was given on the command line that scenarios use.
#[derive(Default)]
pub struct Options {
    /// Shell commands that freeze the server and wake it (`--freeze`, `--wake`).
    pub freeze: Option<String>,
    pub wake: Option<String>,
}

impl Ctx<'_> {
    /// Names what comes next, and measures how soon the app answers.
    pub fn step(&mut self, name: &str) -> Step {
        self.step = name.to_string();
        let started = Instant::now();
        self.call("app_state", json!({}))?;
        let took = started.elapsed();
        if took > HUNG {
            return Err(failed("an answer to a trivial call within 2 s", format!("{took:?}")));
        }
        if took > SLOW {
            self.slow.push(format!("{name}: {} ms", took.as_millis()));
        }
        Ok(())
    }

    pub fn call(&mut self, tool: &str, args: Value) -> Step<Value> {
        self.call_within(tool, args, CALL_LIMIT)
    }

    pub fn call_within(&mut self, tool: &str, args: Value, limit: Duration) -> Step<Value> {
        self.app.call(tool, args, limit).map_err(|e| failed(format!("{tool} to answer"), e.to_string()))
    }

    /// Something to read in the report, without failing.
    pub fn note(&mut self, line: String) {
        self.notes.push(line);
    }

    /// Quits the app and starts it again on the same folders.
    pub fn restart(&mut self) -> Step<bool> {
        self.app.restart().map_err(|e| failed("the app to start again", format!("{e:#}")))
    }

    /// Asks the app to quit and waits up to `limit` for it to end.
    pub fn quit_within(&mut self, limit: Duration) -> bool {
        self.app.ask_to_quit();
        self.app.ended_within(limit)
    }

    /// A folder for files a scenario writes.
    pub fn dir(&self) -> std::path::PathBuf {
        self.app.dir().to_path_buf()
    }

    /// A call that may answer with a tool error, for a tool that may not
    /// work here.
    pub fn try_call(&mut self, tool: &str, args: Value) -> Step<Result<Value, String>> {
        match self.app.call(tool, args, CALL_LIMIT) {
            Ok(v) => Ok(Ok(v)),
            Err(CallError::Tool(e)) => Ok(Err(e)),
            Err(e) => Err(failed(format!("{tool} to answer"), e.to_string())),
        }
    }

    /// Calls `tool` until `done` holds for its answer.
    pub fn wait(&mut self, what: &str, tool: &str, args: Value, done: impl Fn(&Value) -> bool) -> Step<Value> {
        let started = Instant::now();
        loop {
            let got = self.call(tool, args.clone())?;
            if done(&got) {
                return Ok(got);
            }
            if started.elapsed() > WAIT_LIMIT {
                return Err(failed(what, short(&got)));
            }
            std::thread::sleep(POLL);
        }
    }

    pub fn connection(&self) -> Step<String> {
        self.connection.clone().ok_or_else(|| Stop::NotPossible("no connection: connect did not pass".into()))
    }

    /// Something a scenario couldn't check: listed, not failed.
    pub fn gap(&mut self, what: &str) {
        self.gaps.push(what.to_string());
    }

    /// A state a design review may ask to see (`--shots`).
    pub fn picture(&mut self, state: &str) {
        let db = self.db.name.clone();
        if let Some(line) = self.shots.state(self.app, state, &db) {
            self.pictured.push(line);
        }
    }

    /// What the window shows, for a failure.
    fn window_says(&mut self) -> String {
        match self.app.call("ui_read", json!({ "limit": 60 }), Duration::from_secs(10)) {
            Ok(tree) => tree["nodes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|n| n["label"].as_str().or_else(|| n["value"].as_str()).map(|words| format!("{} {words}", n["role"].as_str().unwrap_or(""))))
                .collect::<Vec<_>>()
                .join(" | "),
            // Without the tree, what the front tab says.
            Err(e) => {
                let tab = self.app.call("query_read", json!({ "rows": 3 }), Duration::from_secs(10));
                match tab {
                    Ok(q) => format!("(no tree: {e}) front tab: running={} messages={}", q["running"], q["messages"]),
                    Err(_) => format!("(no tree: {e})"),
                }
            }
        }
    }
}

fn short(v: &Value) -> String {
    let text = v.to_string();
    match text.char_indices().nth(600) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text,
    }
}

/// Runs `scenarios` against `db`: fixtures, the app, each scenario, quit and
/// drop. A hung or dead app is started again for the next scenario.
pub fn run_database(runtime: &Runtime, bin: &Path, db: &Database, scenarios: &[&Scenario], options: &Options, shots: &mut Shots, report: &mut Report) {
    let dialect = Dialect::new(db);
    let unreachable = |report: &mut Report, why: String| {
        for s in scenarios {
            report.set(s.name, &db.name, Cell::NotPossible, Duration::ZERO);
        }
        report.note(format!("{}: {why}", db.name));
    };
    let side = match Side::open(runtime, db) {
        Ok(side) => side,
        Err(e) => return unreachable(report, format!("{} not reachable: {e:#}", engine_word(db.engine))),
    };
    if let Err(e) = dialect.make(&side) {
        dialect.drop_all(&side);
        return unreachable(report, format!("the fixtures could not be made: {e:#}"));
    }
    let dir = std::env::temp_dir().join(format!("je-{}-{}", std::process::id(), db.name));
    let mut app: Option<App> = None;
    let mut connection = None;
    for scenario in scenarios {
        if app.is_none() {
            // A new folder each start, so nothing of a broken run is read.
            let _ = std::fs::remove_dir_all(&dir);
            connection = None;
            match App::start(bin, &dir) {
                Ok(started) => app = Some(started),
                Err(e) => {
                    report.set(scenario.name, &db.name, Cell::Failed, Duration::ZERO);
                    report.note(format!("{} / {}: the app did not start: {e:#}", scenario.name, db.name));
                    continue;
                }
            }
        }
        let Some(running) = app.as_mut() else { continue };
        let mut ctx = Ctx {
            app: running,
            db,
            dialect: &dialect,
            connection: connection.clone(),
            step: "start".into(),
            slow: Vec::new(),
            gaps: Vec::new(),
            shots: &mut *shots,
            pictured: Vec::new(),
            notes: Vec::new(),
            side: &side,
            options,
        };
        let started = Instant::now();
        // Every scenario but the first needs the connection open.
        let result = if scenario.connects { Ok(()) } else { crate::scenarios::ensure_connected(&mut ctx) };
        let result = result.and_then(|()| (scenario.run)(&mut ctx));
        let took = started.elapsed();
        let cell = match result {
            Ok(()) => Cell::Passed,
            Err(Stop::NotPossible(why)) => {
                report.note(format!("{} / {}: not possible: {why}", scenario.name, db.name));
                Cell::NotPossible
            }
            Err(Stop::Failed { expected, got }) => {
                let step = ctx.step.clone();
                let window = ctx.window_says();
                let log = ctx.app.log_tail(12);
                // The words above are the first answer; the file is named,
                // nobody has to open it.
                let picture = ctx.shots.failure(ctx.app, &format!("{}-{}", scenario.name, db.name)).map(|line| format!("\n  {line}")).unwrap_or_default();
                report.note(format!(
                    "FAILED {} / {}\n  step: {step}\n  expected: {expected}\n  got: {got}\n  window: {window}{picture}\n  app log:\n    {}",
                    scenario.name,
                    db.name,
                    log.replace('\n', "\n    ")
                ));
                Cell::Failed
            }
        };
        for slow in ctx.slow.drain(..) {
            report.slow(format!("{} / {}: {slow}", scenario.name, db.name));
        }
        for gap in ctx.gaps.drain(..) {
            report.gap(gap);
        }
        for line in ctx.notes.drain(..) {
            report.note(format!("{} / {}: {line}", scenario.name, db.name));
        }
        for line in ctx.pictured.drain(..) {
            report.note(line);
        }
        connection = ctx.connection.clone();
        report.set(scenario.name, &db.name, cell, took);
        eprintln!("  {}: {cell:?} in {:.1} s", scenario.name, took.as_secs_f64());
        if app.as_ref().is_some_and(|a| a.broken) {
            // Dropping it kills the process.
            app = None;
        }
    }
    if let Some(app) = app.take()
        && !app.quit()
    {
        report.note(format!("{}: the app did not quit by itself", db.name));
    }
    dialect.drop_all(&side);
    let _ = std::fs::remove_dir_all(&dir);
}
