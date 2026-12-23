//! Crash and bug reports (phase 27), headless: a fake transport and a
//! temporary folder. Nothing is posted anywhere.
//!
//! Run: `cargo test -p jnana --test app reporting::`.

use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::common::*;
use gpui_kit::TestAppContext;
use gpui_kit::test::TestQueryExt as _;
use jnana::ShellCommand;
use jnana::reporting::{self, Setup};
use jnana_report::{Dsn, Facts, Transport};

#[derive(Default)]
struct Fake {
    posts: Mutex<Vec<String>>,
    offline: AtomicBool,
}

impl Transport for Fake {
    fn post(&self, _: &str, _: &str, body: &[u8]) -> io::Result<()> {
        if self.offline.load(Ordering::SeqCst) {
            return Err(io::Error::other("curl: (6) Could not resolve host"));
        }
        self.posts.lock().unwrap().push(String::from_utf8_lossy(body).into_owned());
        Ok(())
    }
}

struct Rig {
    fake: Arc<Fake>,
    folder: PathBuf,
}

/// A process id that is surely gone.
const DEAD: u32 = 999_999_999;

impl Rig {
    fn new() -> Self {
        let folder = config_dir().join(format!("report-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&folder).unwrap();
        Self { fake: Arc::new(Fake::default()), folder }
    }

    fn setup(&self) -> Setup {
        Setup {
            transport: self.fake.clone(),
            folder: Some(self.folder.clone()),
            dsn: Dsn::parse("https://key@example.test/1"),
            facts: Facts {
                version: "0.1.0".into(),
                commit: "abc".into(),
                os: "macOS".into(),
                os_version: "15.2".into(),
                arch: "arm64".into(),
                environment: "development".into(),
            },
            diagnostics: Some(self.folder.join("diagnostics")),
            automation: false,
        }
    }

    /// An earlier run that crashed outside Rust: its marker and macOS's report.
    fn crashed_before(&self) {
        let running = self.folder.join("reports/running");
        fs::create_dir_all(&running).unwrap();
        fs::write(running.join(format!("{DEAD}.json")), format!(r#"{{"pid":{DEAD},"at":"2026-01-01T00:00:00Z"}}"#)).unwrap();
        fs::create_dir_all(self.folder.join("diagnostics")).unwrap();
        let body = format!(r#"{{"pid":{DEAD},"faultingThread":0,"threads":[{{"frames":[{{"symbol":"CFRelease"}}]}}]}}"#);
        fs::write(self.folder.join("diagnostics/Jnana-1.ips"), format!("{{}}\n{body}")).unwrap();
    }

    /// As at launch: the run starts, then the workspace asks.
    fn launch(&self, ui: &Ui, cx: &mut TestAppContext, setup: Setup) {
        ui.act(cx, move |window, cx| {
            reporting::configure_for_test(setup, cx);
            reporting::ask(window, cx);
        });
    }

    fn posts(&self) -> Vec<String> {
        self.fake.posts.lock().unwrap().clone()
    }
}

fn says(ui: &Ui, cx: &mut TestAppContext, text: &str) -> bool {
    ui.look(cx, |w, _| {
        has_visible_label(w, text) || w.find_all_by_role(gpui_kit::Role::Label).iter().any(|e| e.visible() && e.value() == Some(text))
    })
}

/// A line of a report's text holds `part` (it may be scrolled out of view).
fn shows_line(ui: &Ui, cx: &mut TestAppContext, part: &str) -> bool {
    ui.look(cx, |w, _| w.find_all_by_role(gpui_kit::Role::Label).iter().any(|e| e.value().is_some_and(|v| v.contains(part))))
}

fn there(ui: &Ui, cx: &mut TestAppContext, id: &'static str) -> bool {
    ui.look(cx, |w, _| shown(w, id))
}

/// Lets a closing dialog's way out play.
fn settle(ui: &Ui, cx: &mut TestAppContext) {
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    ui.look(cx, |_, _| {});
}

fn press(ui: &Ui, cx: &mut TestAppContext, id: &'static str) {
    ui.click(cx, id);
    settle(ui, cx);
}

fn command(ui: &Ui, cx: &mut TestAppContext, command: ShellCommand) {
    ui.act(cx, move |window, cx| ui.workspace.update(cx, |ws, cx| ws.run_command(command, window, cx)));
    settle(ui, cx);
}

fn about(ui: &Ui, cx: &mut TestAppContext) {
    command(ui, cx, ShellCommand::Preferences);
    press(ui, cx, "pref-About");
}

#[gpui_kit::test]
fn until_it_is_started_and_under_automation_reporting_is_off(cx: &mut TestAppContext) {
    let ui = boot(cx);
    command(&ui, cx, ShellCommand::ReportProblem);
    assert!(!there(&ui, cx, "report-problem") && !there(&ui, cx, "report-ask"));
    assert!(says(&ui, cx, "Reporting is off in this build"), "About says so instead");
    press(&ui, cx, "pref-done");
    let rig = Rig::new();
    rig.crashed_before();
    rig.launch(&ui, cx, Setup { automation: true, ..rig.setup() });
    assert!(!there(&ui, cx, "report-ask"));
    about(&ui, cx);
    assert!(says(&ui, cx, "The automation driver is on."));
    assert!(!there(&ui, cx, "prefs-privacy-switch") && !there(&ui, cx, "prefs-privacy-report-open"));
    assert!(rig.posts().is_empty());
}

#[gpui_kit::test]
fn the_first_question_shows_an_example_and_a_no_sends_nothing_ever(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let rig = Rig::new();
    rig.launch(&ui, cx, rig.setup());
    assert!(says(&ui, cx, "Send crash reports?"));
    assert!(there(&ui, cx, "report-ask-never"));
    press(&ui, cx, "report-ask-more");
    assert!(says(&ui, cx, "Example report"));
    assert!(says(&ui, cx, "Made-up values, to show what a report holds. Nothing is sent."));
    press(&ui, cx, "report-text-quiet");
    press(&ui, cx, "report-ask-quiet");
    assert!(!there(&ui, cx, "report-ask"));
    rig.launch(&ui, cx, rig.setup());
    assert!(!there(&ui, cx, "report-ask"), "asked once");
    about(&ui, cx);
    assert!(says(&ui, cx, "Off. Report a problem still works.") && says(&ui, cx, "No reports sent"));
    assert!(rig.posts().is_empty());
    press(&ui, cx, "prefs-privacy-switch");
    assert!(says(&ui, cx, "Crashes and Jnana's own errors."));
}

#[gpui_kit::test]
fn after_a_crash_the_report_is_shown_and_sent_only_on_a_yes(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let rig = Rig::new();
    rig.crashed_before();
    rig.launch(&ui, cx, rig.setup());
    assert!(says(&ui, cx, "Jnana closed unexpectedly"));
    press(&ui, cx, "report-ask-more");
    assert!(says(&ui, cx, "Not sent yet.") && shows_line(&ui, cx, "\"CFRelease\""));
    press(&ui, cx, "report-text-quiet");
    assert!(rig.posts().is_empty());
    press(&ui, cx, "report-ask-primary");
    assert_eq!(rig.posts().len(), 1);
    assert!(rig.posts()[0].contains("CFRelease"));
    about(&ui, cx);
    assert!(says(&ui, cx, "Crash"));
}

#[gpui_kit::test]
fn a_written_report_keeps_its_words_when_it_fails_and_is_listed_as_sent(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let rig = Rig::new();
    rig.launch(&ui, cx, rig.setup());
    press(&ui, cx, "report-ask-quiet");
    command(&ui, cx, ShellCommand::ReportProblem);
    press(&ui, cx, "report-problem-primary");
    assert!(there(&ui, cx, "report-problem") && rig.posts().is_empty(), "nothing to send yet");
    ui.type_text(cx, "the grid froze");
    rig.fake.offline.store(true, Ordering::SeqCst);
    press(&ui, cx, "report-problem-primary");
    assert!(says(&ui, cx, "Couldn't send") && says(&ui, cx, "Nothing was sent. Your words are still here."));
    rig.fake.offline.store(false, Ordering::SeqCst);
    assert!(rig.posts().is_empty(), "not tried again by itself");
    press(&ui, cx, "report-failed-primary");
    assert!(says(&ui, cx, "Report sent"));
    assert!(rig.posts()[0].contains("the grid froze"));
    press(&ui, cx, "report-sent-primary");
    about(&ui, cx);
    assert!(says(&ui, cx, "Your report"));
    let id = cx.update(|cx| reporting::reporting(cx).read(cx).sent()[0].id);
    ui.click(cx, gpui_kit::SharedString::from(format!("prefs-sent-{}", id.simple())));
    settle(&ui, cx);
    assert!(shows_line(&ui, cx, "\"formatted\": \"the grid froze\""), "exactly as sent");
}
