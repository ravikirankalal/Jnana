//! Crash and bug reports in the app (phase 27, docs/PHASE27.md): the one
//! owner of the reporting state: whether this copy can report, the user's
//! answer, sending off the UI thread, the list of what was sent, and the
//! clean-quit marker.
//!
//! No agent or automation tool reaches it: no GPUI action sends a report or
//! changes the answer, and while the automation driver is on, reporting is
//! off altogether. Until `capture` and `start` run (`main.rs` only), it is
//! off too, so no test can post anything.
//!
//! - `dialogs.rs`: the question, Report a problem and a report's text.
//!
//! Not here: what a report holds, storing and sending it (`crates/report`)
//! or the Preferences group (`preferences/privacy.rs`).

mod dialogs;

use std::io;
use std::path::PathBuf;
use std::sync::Arc;

use futures::StreamExt as _;
use gpui_kit::{App, AppContext as _, Context, Entity, Global, Task};
use jnana_report::{Curl, DSN, Dsn, Facts, Reporter, Sent, Transport};

pub use dialogs::{ask, report_problem};
pub(crate) use dialogs::{kind_glyph, show_sent};

/// What a reporter is made from.
pub struct Setup {
    pub transport: Arc<dyn Transport>,
    /// Jnana's settings folder.
    pub folder: Option<PathBuf>,
    pub dsn: Option<Dsn>,
    pub facts: Facts,
    /// Where macOS writes its crash reports, on a Mac.
    pub diagnostics: Option<PathBuf>,
    pub automation: bool,
}

impl Setup {
    /// This process, as it really is.
    fn this_process() -> Self {
        #[cfg(all(debug_assertions, unix))]
        let automation = std::env::var_os(crate::automation::ENV).is_some_and(|v| v == "1");
        #[cfg(not(all(debug_assertions, unix)))]
        let automation = false;
        let mac = cfg!(target_os = "macos");
        Self {
            transport: Arc::new(Curl),
            folder: jnana_db::Store::default_dir().ok(),
            dsn: Dsn::parse(DSN),
            facts: Facts {
                version: env!("CARGO_PKG_VERSION").into(),
                commit: env!("JNANA_GIT_COMMIT").into(),
                os: if mac { "macOS" } else { std::env::consts::OS }.into(),
                os_version: os_version(),
                arch: match std::env::consts::ARCH {
                    "aarch64" => "arm64",
                    other => other,
                }
                .into(),
                environment: if cfg!(debug_assertions) { "development" } else { "production" }.into(),
            },
            diagnostics: std::env::var_os("HOME").filter(|_| mac).map(|h| PathBuf::from(h).join("Library/Logs/DiagnosticReports")),
            automation,
        }
    }

    fn reporter(self) -> Result<Reporter, Off> {
        if self.automation {
            return Err(Off::Automation);
        }
        let dsn = self.dsn.ok_or(Off::NoKey)?;
        let folder = self.folder.ok_or(Off::NoFolder)?;
        Ok(Reporter::new(jnana_report::Setup { folder, facts: self.facts, dsn, transport: self.transport, diagnostics: self.diagnostics }))
    }
}

/// The macOS version, from the system's own file; empty elsewhere.
fn os_version() -> String {
    let plist = std::fs::read_to_string("/System/Library/CoreServices/SystemVersion.plist").unwrap_or_default();
    plist
        .split_once("<key>ProductVersion</key>")
        .and_then(|(_, rest)| rest.split_once("<string>"))
        .and_then(|(_, rest)| rest.split_once("</string>"))
        .map(|(version, _)| version.to_string())
        .unwrap_or_default()
}

/// Why nothing is reported: then nothing is captured or posted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Off {
    NotStarted,
    Automation,
    NoKey,
    NoFolder,
}

pub struct Reporting {
    reporter: Result<Reporter, Off>,
    sent: Vec<Sent>,
    save_error: Option<String>,
    sending: Option<Task<()>>,
    /// Something was recorded while a send was under way.
    again: bool,
    faults: Option<Task<()>>,
}

struct GlobalReporting(Entity<Reporting>);
impl Global for GlobalReporting {}

/// Creates the state, off.
pub(crate) fn init(cx: &mut App) {
    let state = cx.new(|_| Reporting { reporter: Err(Off::NotStarted), sent: Vec::new(), save_error: None, sending: None, again: false, faults: None });
    cx.set_global(GlobalReporting(state));
    cx.on_app_quit(|cx| {
        if let Ok(reporter) = &reporting(cx).read(cx).reporter {
            reporter.end_run();
        }
        async {}
    })
    .detach();
}

/// The one reporting state.
pub fn reporting(cx: &App) -> Entity<Reporting> {
    cx.global::<GlobalReporting>().0.clone()
}

/// Hooks panics, as early as `main.rs` can: it only ever writes a file.
pub fn capture() {
    if let Ok(reporter) = Setup::this_process().reporter() {
        jnana_report::install(reporter);
    }
}

/// Starts this run (`main.rs`, before the window): learns how earlier runs
/// ended and sends what waits, if the answer is yes.
pub fn start(cx: &mut App) {
    let reporter = jnana_report::installed().ok_or_else(|| Setup::this_process().reporter().err().unwrap_or(Off::NotStarted));
    let (faulted, mut faults) = futures::channel::mpsc::unbounded::<()>();
    jnana_report::on_fault(move || _ = faulted.unbounded_send(()));
    reporting(cx).update(cx, |state, cx| {
        state.adopt(reporter, cx);
        state.faults = Some(cx.spawn(async move |this, cx| {
            while faults.next().await.is_some() {
                if this.update(cx, |this, cx| this.send_waiting(cx)).is_err() {
                    return;
                }
            }
        }));
    });
    // QA: a real panic on the UI thread, in debug builds only.
    #[cfg(debug_assertions)]
    if std::env::var_os("JNANA_FORCE_PANIC").is_some_and(|v| v == "1") {
        cx.spawn(async move |cx| {
            cx.background_executor().timer(std::time::Duration::from_secs(5)).await;
            cx.update(|_| panic!("JNANA_FORCE_PANIC"));
        })
        .detach();
    }
}

/// For the headless tests: a run started with `setup`. Never in a built app,
/// so a release can't be pointed elsewhere.
#[cfg(feature = "test-support")]
pub fn configure_for_test(setup: Setup, cx: &mut App) {
    let reporter = setup.reporter();
    reporting(cx).update(cx, |state, cx| state.adopt(reporter, cx));
}

impl Reporting {
    fn adopt(&mut self, reporter: Result<Reporter, Off>, cx: &mut Context<Self>) {
        self.reporter = reporter;
        if let Ok(reporter) = &self.reporter {
            reporter.begin_run();
            self.sent = reporter.sent();
        }
        self.send_waiting(cx);
        cx.notify();
    }

    pub fn off(&self) -> Option<Off> {
        self.reporter.as_ref().err().copied()
    }

    /// The answer, if one was given.
    pub fn consent(&self) -> Option<bool> {
        self.reporter.as_ref().ok()?.consent()
    }

    /// Why the answer couldn't be saved.
    pub fn save_error(&self) -> Option<&str> {
        self.save_error.as_deref()
    }

    /// The reports sent, newest first.
    pub fn sent(&self) -> &[Sent] {
        &self.sent
    }

    /// The answer: the switch, or the question's buttons.
    pub fn set_consent(&mut self, yes: bool, cx: &mut Context<Self>) {
        let Ok(reporter) = &self.reporter else { return };
        self.save_error = reporter.set_consent(yes).err().map(|e| format!("Couldn't save this: {e}"));
        self.send_waiting(cx);
        cx.notify();
    }

    /// Sends what waits, on a background thread, one send at a time.
    fn send_waiting(&mut self, cx: &mut Context<Self>) {
        let Ok(reporter) = self.reporter.clone() else { return };
        if reporter.consent() != Some(true) {
            return;
        }
        if self.sending.is_some() {
            self.again = true;
            return;
        }
        self.sending = Some(cx.spawn(async move |this, cx| {
            cx.background_spawn(async move { reporter.send_waiting() }).await;
            _ = this.update(cx, |this, cx| {
                this.sending = None;
                this.refresh(cx);
                if std::mem::take(&mut this.again) {
                    this.send_waiting(cx);
                }
            });
        }));
    }

    /// Sends the user's words now, off the UI thread.
    fn send_problem(&mut self, words: String, cx: &mut Context<Self>) -> Task<io::Result<()>> {
        let Ok(reporter) = self.reporter.clone() else { return Task::ready(Err(io::Error::other("reporting is off"))) };
        cx.spawn(async move |this, cx| {
            let result = cx.background_spawn(async move { reporter.send_problem(&words) }).await;
            _ = this.update(cx, |this, cx| this.refresh(cx));
            result
        })
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        if let Ok(reporter) = &self.reporter {
            self.sent = reporter.sent();
            cx.notify();
        }
    }
}
