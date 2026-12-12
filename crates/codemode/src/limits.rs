//! Limits of one run, and the `Interrupt` handle that stops it.
//!
//! Code time counts only JavaScript executing: time spent awaiting a host call
//! (the database, the user) is not code time. Whole run is wall time minus the
//! spans the embedder marks as waiting for the user
//! ([`Interrupt::set_waiting_for_user`]).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::Thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// The limits a run takes when it starts. A run never sees later changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limits {
    /// JavaScript running, not counting awaited host calls.
    pub code_time: Duration,
    /// Wall time of the whole run, not counting waits for the user.
    pub whole_run: Duration,
    /// Ceiling of the run's JavaScript heap, in bytes.
    pub memory_bytes: usize,
    /// Calls of `jnana.*` the run may make.
    pub steps: u32,
}

impl Limits {
    pub const DEFAULT_CODE_TIME: Duration = Duration::from_secs(30);
    pub const DEFAULT_WHOLE_RUN: Duration = Duration::from_secs(30 * 60);
    pub const DEFAULT_MEMORY_BYTES: usize = 64 * 1024 * 1024;
    pub const DEFAULT_STEPS: u32 = 200;
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            code_time: Self::DEFAULT_CODE_TIME,
            whole_run: Self::DEFAULT_WHOLE_RUN,
            memory_bytes: Self::DEFAULT_MEMORY_BYTES,
            steps: Self::DEFAULT_STEPS,
        }
    }
}

/// Which limit ended a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LimitKind {
    CodeTime,
    WholeRun,
    Memory,
    Steps,
}

impl LimitKind {
    /// The limit named with its value, for the answer's `message`
    /// ("Code time limit reached: 30 s of JavaScript").
    pub fn message(self, limits: &Limits) -> String {
        match self {
            LimitKind::CodeTime => format!(
                "Code time limit reached: {} of JavaScript running (waits for the database or the user don't count)",
                fmt_duration(limits.code_time)
            ),
            LimitKind::WholeRun => format!(
                "Whole run limit reached: {} (waits for the user don't count)",
                fmt_duration(limits.whole_run)
            ),
            LimitKind::Memory => format!(
                "Memory limit reached: {} MB of JavaScript heap",
                limits.memory_bytes / (1024 * 1024)
            ),
            LimitKind::Steps => format!("Steps limit reached: {} calls of jnana.*", limits.steps),
        }
    }

    /// What to do about it.
    pub fn hint(self) -> &'static str {
        match self {
            LimitKind::CodeTime => "do less work in JavaScript per run, or let SQL do the heavy lifting",
            LimitKind::WholeRun => "split the work into several shorter runs",
            LimitKind::Memory => "keep less in memory: return or aggregate less, or let SQL aggregate",
            LimitKind::Steps => "split the work into several runs, or do more in each statement",
        }
    }
}

fn fmt_duration(d: Duration) -> String {
    let s = d.as_secs();
    if s >= 60 && s % 60 == 0 {
        format!("{} min", s / 60)
    } else if s > 0 {
        format!("{s} s")
    } else {
        format!("{} ms", d.as_millis())
    }
}

/// Who or what stopped a run. Serialized as the answer's `by`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopBy {
    /// The user pressed Stop code run.
    User,
    /// The agent called `stop`, or left (decision 11).
    Agent,
    /// A limit was reached.
    Limit(LimitKind),
    /// Jnana is quitting (decision 13).
    Jnana,
}

impl StopBy {
    /// The answer's `by` value: "user", "agent", "limit" or "jnana".
    pub fn as_str(self) -> &'static str {
        match self {
            StopBy::User => "user",
            StopBy::Agent => "agent",
            StopBy::Limit(_) => "limit",
            StopBy::Jnana => "jnana",
        }
    }
}

/// A cloneable handle that stops a run from any thread, and tells the run when
/// it waits for the user (so whole-run time pauses).
#[derive(Clone)]
pub struct Interrupt {
    pub(crate) inner: Arc<Control>,
}

impl std::fmt::Debug for Interrupt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Interrupt").field("stopped", &self.stopped()).finish()
    }
}

impl Default for Interrupt {
    fn default() -> Self {
        Self::new()
    }
}

impl Interrupt {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Control::default()),
        }
    }

    /// Stop the run. The first reason wins; later calls change nothing.
    /// JavaScript that is executing is interrupted at its next check, and a host
    /// call being awaited is dropped (its future is cancelled).
    pub fn stop(&self, by: StopBy) {
        self.inner.stop(by);
    }

    /// Why the run was stopped, if it was.
    pub fn stopped(&self) -> Option<StopBy> {
        *self.inner.stop.lock().unwrap()
    }

    /// Mark the start or end of a wait for the user (an approval card, a handed
    /// statement, a Commit). That time does not count toward the whole run.
    pub fn set_waiting_for_user(&self, waiting: bool) {
        let mut c = self.inner.clock.lock().unwrap();
        match (waiting, c.user_wait_since) {
            (true, None) => c.user_wait_since = Some(Instant::now()),
            (false, Some(since)) => {
                c.user_waited += since.elapsed();
                c.user_wait_since = None;
            }
            _ => {}
        }
    }

    /// JavaScript time used so far.
    pub fn code_time(&self) -> Duration {
        self.inner.clock.lock().unwrap().code_time()
    }
}

#[derive(Default)]
pub(crate) struct Control {
    pub(crate) stop: Mutex<Option<StopBy>>,
    stopping: AtomicBool,
    pub(crate) clock: Mutex<Clock>,
    pub(crate) thread: Mutex<Option<Thread>>,
}

#[derive(Default)]
pub(crate) struct Clock {
    started: Option<Instant>,
    code_used: Duration,
    slice: Option<Instant>,
    user_waited: Duration,
    user_wait_since: Option<Instant>,
}

impl Clock {
    pub(crate) fn code_time(&self) -> Duration {
        self.code_used + self.slice.map(|s| s.elapsed()).unwrap_or_default()
    }

    fn whole_run(&self) -> Duration {
        let Some(started) = self.started else {
            return Duration::ZERO;
        };
        let waiting = self.user_waited + self.user_wait_since.map(|s| s.elapsed()).unwrap_or_default();
        started.elapsed().saturating_sub(waiting)
    }
}

impl Control {
    pub(crate) fn stop(&self, by: StopBy) {
        {
            let mut s = self.stop.lock().unwrap();
            if s.is_none() {
                *s = Some(by);
            }
        }
        self.stopping.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.lock().unwrap().as_ref() {
            t.unpark();
        }
    }

    pub(crate) fn stopped(&self) -> Option<StopBy> {
        if !self.stopping.load(Ordering::SeqCst) {
            return None;
        }
        *self.stop.lock().unwrap()
    }

    pub(crate) fn begin(&self) {
        *self.thread.lock().unwrap() = Some(std::thread::current());
        self.clock.lock().unwrap().started = Some(Instant::now());
    }

    /// Start counting code time (JavaScript is about to run).
    pub(crate) fn code_start(&self) {
        let mut c = self.clock.lock().unwrap();
        if c.slice.is_none() {
            c.slice = Some(Instant::now());
        }
    }

    /// Stop counting code time (JavaScript returned control).
    pub(crate) fn code_end(&self) {
        let mut c = self.clock.lock().unwrap();
        if let Some(s) = c.slice.take() {
            c.code_used += s.elapsed();
        }
    }

    pub(crate) fn code_used(&self) -> Duration {
        self.clock.lock().unwrap().code_time()
    }

    /// Check the stop flag and the time limits; a reached limit stops the run.
    pub(crate) fn check(&self, limits: &Limits) -> Option<StopBy> {
        if let Some(by) = self.stopped() {
            return Some(by);
        }
        let (code, whole) = {
            let c = self.clock.lock().unwrap();
            (c.code_time(), c.whole_run())
        };
        if code > limits.code_time {
            self.stop(StopBy::Limit(LimitKind::CodeTime));
        } else if whole > limits.whole_run {
            self.stop(StopBy::Limit(LimitKind::WholeRun));
        }
        self.stopped()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_stop_wins() {
        let i = Interrupt::new();
        assert_eq!(i.stopped(), None);
        i.stop(StopBy::User);
        i.stop(StopBy::Agent);
        assert_eq!(i.stopped(), Some(StopBy::User));
    }

    #[test]
    fn limit_messages_name_the_value() {
        let l = Limits::default();
        assert!(LimitKind::CodeTime.message(&l).contains("30 s"));
        assert!(LimitKind::WholeRun.message(&l).contains("30 min"));
        assert!(LimitKind::Memory.message(&l).contains("64 MB"));
        assert!(LimitKind::Steps.message(&l).contains("200"));
        assert_eq!(StopBy::Limit(LimitKind::Memory).as_str(), "limit");
    }

    #[test]
    fn user_waits_do_not_count_toward_whole_run() {
        let i = Interrupt::new();
        i.inner.begin();
        i.set_waiting_for_user(true);
        std::thread::sleep(Duration::from_millis(60));
        let limits = Limits {
            whole_run: Duration::from_millis(40),
            ..Limits::default()
        };
        assert_eq!(i.inner.check(&limits), None);
        i.set_waiting_for_user(false);
        assert_eq!(i.inner.check(&limits), None);
    }
}
