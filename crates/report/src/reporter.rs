//! The reporter: the user's answer, what a run's start learns about earlier
//! runs, and sending. Nothing waiting is sent without a yes; a report the
//! user writes is sent only by their Send, and not tried again by itself.
//!
//! Not here: the files (`store.rs`), capture (`capture.rs`) or the screens
//! (`crates/app`).

use std::io;
use std::path::PathBuf;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::event::{self, Facts, What};
use crate::macos;
use crate::send::{Dsn, Transport};
use crate::store::{Sent, Store, Waiting};

/// Everything a reporter is given.
pub struct Setup {
    /// Jnana's settings folder.
    pub folder: PathBuf,
    pub facts: Facts,
    pub dsn: Dsn,
    pub transport: Arc<dyn Transport>,
    /// Where macOS writes its crash reports, on a Mac.
    pub diagnostics: Option<PathBuf>,
}

/// Cheap to clone; the state is on disk.
#[derive(Clone)]
pub struct Reporter {
    inner: Arc<Inner>,
}

struct Inner {
    store: Store,
    facts: Facts,
    dsn: Dsn,
    transport: Arc<dyn Transport>,
    diagnostics: Option<PathBuf>,
}

impl Reporter {
    pub fn new(setup: Setup) -> Self {
        let Setup { folder, facts, dsn, transport, diagnostics } = setup;
        Self { inner: Arc::new(Inner { store: Store::new(&folder), facts, dsn, transport, diagnostics }) }
    }

    /// The answer, if one was given.
    pub fn consent(&self) -> Option<bool> {
        self.inner.store.consent()
    }

    /// Saves the answer; a no deletes every waiting report.
    pub fn set_consent(&self, yes: bool) -> io::Result<()> {
        self.inner.store.set_consent(yes)?;
        if !yes {
            for report in self.inner.store.waiting() {
                self.inner.store.remove_waiting(report.id);
            }
        }
        Ok(())
    }

    /// Keeps a report to be sent, unless the answer is no.
    pub fn record(&self, what: What) {
        if self.consent() == Some(false) {
            return;
        }
        let report = self.waiting_report(what, std::process::id(), Utc::now(), None);
        if let Err(e) = self.inner.store.put_waiting(&report) {
            log::warn!("report: couldn't keep a report: {e}");
        }
    }

    fn waiting_report(&self, what: What, pid: u32, at: DateTime<Utc>, fatal: Option<bool>) -> Waiting {
        Waiting { id: Uuid::new_v4(), at, pid, fatal, facts: self.inner.facts.clone(), what }
    }

    /// At launch: says which earlier panics ended Jnana (their run never
    /// quit), takes macOS's report for a run that crashed without one of
    /// ours, and marks this run as started.
    pub fn begin_run(&self) {
        let (store, me) = (&self.inner.store, std::process::id());
        let dead: Vec<(u32, DateTime<Utc>)> = store.marked().into_iter().filter(|(pid, _)| *pid == me || !alive(*pid)).collect();
        let running: Vec<u32> = store.marked().into_iter().map(|(pid, _)| pid).filter(|p| *p != me && alive(*p)).collect();
        let waiting = store.waiting();
        for mut report in waiting.iter().cloned() {
            if report.fatal.is_some() || !matches!(report.what, What::Panic { .. }) || running.contains(&report.pid) {
                continue;
            }
            report.fatal = Some(dead.iter().any(|(pid, _)| *pid == report.pid));
            if let Err(e) = store.put_waiting(&report) {
                log::warn!("report: {e}");
            }
        }
        for (pid, started) in dead {
            let ours = waiting.iter().any(|w| w.pid == pid && matches!(w.what, What::Panic { .. }));
            if !ours
                && self.consent() != Some(false)
                && let Some(functions) = self.inner.diagnostics.as_deref().and_then(|d| macos::functions(d, pid, started))
            {
                let report = self.waiting_report(What::SystemCrash { functions }, pid, Utc::now(), Some(true));
                if let Err(e) = store.put_waiting(&report) {
                    log::warn!("report: {e}");
                }
            }
            store.unmark(pid);
        }
        if let Err(e) = store.mark_running(me, Utc::now()) {
            log::warn!("report: couldn't mark this run: {e}");
        }
    }

    /// This run quit cleanly.
    pub fn end_run(&self) {
        self.inner.store.unmark(std::process::id());
    }

    /// The newest waiting report of a crash that ended Jnana, as it would be
    /// sent.
    pub fn crash(&self) -> Option<String> {
        let report = self.inner.store.waiting().into_iter().rev().find(|w| match w.what {
            What::Panic { .. } => w.fatal == Some(true),
            What::SystemCrash { .. } => true,
            _ => false,
        })?;
        Some(self.text(&report))
    }

    /// The waiting reports.
    pub fn waiting(&self) -> Vec<Waiting> {
        self.inner.store.waiting()
    }

    /// The reports sent, newest first.
    pub fn sent(&self) -> Vec<Sent> {
        self.inner.store.sent()
    }

    /// Sends what waits, if the answer is yes; stops at the first failure
    /// (the next launch tries again). A panic of this very run waits until it
    /// is known whether it ended Jnana. Blocks: not for the UI thread.
    pub fn send_waiting(&self) {
        if self.consent() != Some(true) {
            return;
        }
        for report in self.inner.store.waiting() {
            if report.fatal.is_none() && matches!(report.what, What::Panic { .. }) {
                continue;
            }
            // Asked again each time: the answer can change while sending.
            if self.consent() != Some(true) {
                return;
            }
            let text = self.text(&report);
            let kind = event::kind(&report.what, report.fatal == Some(true));
            if let Err(e) = self.post(report.id, &text) {
                log::info!("report: not sent: {e}");
                return;
            }
            self.inner.store.remove_waiting(report.id);
            self.keep_sent(Sent { id: report.id, kind, sent_at: Utc::now(), text });
        }
    }

    /// A report of `words` as it would be sent now.
    pub fn problem_text(&self, words: &str) -> String {
        self.text(&self.waiting_report(What::Problem { words: words.into() }, std::process::id(), Utc::now(), None))
    }

    /// Sends the user's words now. Blocks: not for the UI thread.
    pub fn send_problem(&self, words: &str) -> io::Result<()> {
        let report = self.waiting_report(What::Problem { words: words.into() }, std::process::id(), Utc::now(), None);
        let text = self.text(&report);
        self.post(report.id, &text)?;
        self.keep_sent(Sent { id: report.id, kind: event::Kind::Problem, sent_at: Utc::now(), text });
        Ok(())
    }

    /// What a report looks like, made as a real one is, from made-up values.
    pub fn example(&self) -> String {
        let what = What::Panic {
            file: Some("crates/query/src/tab.rs".into()),
            line: Some(212),
            functions: vec!["jnana_query::tab::render".into(), "jnana::workspace::render".into()],
        };
        let at = DateTime::from_timestamp(1_767_225_600, 0).unwrap_or_default();
        event::text(&self.inner.facts, "00000000-0000-0000-0000-000000000000", Uuid::nil(), at, &what, true)
    }

    fn text(&self, report: &Waiting) -> String {
        let install = self.inner.store.install_id();
        event::text(&report.facts, &install, report.id, report.at, &report.what, report.fatal == Some(true))
    }

    fn post(&self, id: Uuid, text: &str) -> io::Result<()> {
        let dsn = &self.inner.dsn;
        self.inner.transport.post(dsn.url(), &dsn.auth(&self.inner.facts.version), &dsn.envelope(id, text))
    }

    fn keep_sent(&self, sent: Sent) {
        if let Err(e) = self.inner.store.put_sent(&sent) {
            log::warn!("report: sent, but couldn't keep a copy: {e}");
        }
    }
}

#[cfg(unix)]
fn alive(pid: u32) -> bool {
    // Signal 0 asks only whether the process is there.
    libc::pid_t::try_from(pid).is_ok_and(|pid| pid > 0 && unsafe { libc::kill(pid, 0) } == 0)
}

#[cfg(not(unix))]
fn alive(_: u32) -> bool {
    false
}
