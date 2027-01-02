//! What a report holds, when it leaves, and what is learnt from a run that
//! didn't quit. A fake transport: nothing is posted anywhere.

use std::fs;
use std::io;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use jnana_report::{Dsn, Facts, Fault, Kind, Reporter, Setup, Transport, What};
use serde_json::Value;

#[derive(Default)]
struct Fake {
    posts: Mutex<Vec<(String, String, String)>>,
    offline: AtomicBool,
}

impl Transport for Fake {
    fn post(&self, url: &str, auth: &str, body: &[u8]) -> io::Result<()> {
        if self.offline.load(Ordering::SeqCst) {
            return Err(io::Error::other("curl: (6) Could not resolve host"));
        }
        self.posts.lock().unwrap().push((url.into(), auth.into(), String::from_utf8_lossy(body).into_owned()));
        Ok(())
    }
}

fn reporter(folder: &Path, fake: &Arc<Fake>) -> Reporter {
    Reporter::new(Setup {
        folder: folder.to_path_buf(),
        facts: Facts {
            version: "0.1.0".into(),
            commit: "abc123".into(),
            os: "macOS".into(),
            os_version: "15.2".into(),
            arch: "arm64".into(),
            environment: "development".into(),
        },
        dsn: Dsn::parse("https://key@example.test/42").unwrap(),
        transport: fake.clone(),
        diagnostics: Some(folder.join("diagnostics")),
    })
}

/// The event inside the envelope posted `i`th.
fn event(fake: &Fake, i: usize) -> (String, Value) {
    let body = fake.posts.lock().unwrap()[i].2.clone();
    let text = body.splitn(3, '\n').nth(2).unwrap().trim_end().to_string();
    let item: Value = serde_json::from_str(body.lines().nth(1).unwrap()).unwrap();
    assert_eq!(item["length"], text.len(), "the item's length is the event's");
    let json = serde_json::from_str(&text).unwrap();
    (text, json)
}

#[test]
fn nothing_leaves_without_a_yes_and_a_no_deletes_what_waits() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(Fake::default());
    let r = reporter(dir.path(), &fake);
    r.record(What::Internal { code: Fault::CodeSandbox.code().into() });
    r.send_waiting();
    assert!(fake.posts.lock().unwrap().is_empty(), "unanswered");
    assert_eq!(r.waiting().len(), 1);
    r.set_consent(false).unwrap();
    assert!(r.waiting().is_empty());
    r.record(What::Internal { code: "x".into() });
    r.send_waiting();
    assert!(r.waiting().is_empty() && fake.posts.lock().unwrap().is_empty(), "after a no nothing is even kept");
}

#[test]
fn a_report_holds_the_named_fields_and_is_kept_exactly_as_sent() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(Fake::default());
    let r = reporter(dir.path(), &fake);
    r.set_consent(true).unwrap();
    r.record(What::Internal { code: Fault::CodeSandbox.code().into() });
    r.send_waiting();
    let (url, auth, _) = fake.posts.lock().unwrap()[0].clone();
    assert_eq!(url, "https://example.test/api/42/envelope/");
    assert!(auth.contains("sentry_key=key"));
    let (text, json) = event(&fake, 0);
    let mut fields: Vec<&str> = json.as_object().unwrap().keys().map(String::as_str).collect();
    fields.sort_unstable();
    assert_eq!(fields, ["contexts", "environment", "event_id", "level", "message", "platform", "release", "tags", "timestamp", "user"]);
    assert_eq!(json["release"], "jnana@0.1.0+abc123");
    assert_eq!(json["message"]["formatted"], "code-sandbox");
    assert_eq!(r.sent()[0].text, text);
    assert_eq!(r.sent()[0].kind, Kind::Internal);
    assert!(r.waiting().is_empty());
}

#[test]
fn a_failed_automatic_report_waits_and_a_failed_written_one_does_not() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(Fake::default());
    fake.offline.store(true, Ordering::SeqCst);
    let r = reporter(dir.path(), &fake);
    r.set_consent(true).unwrap();
    r.record(What::Internal { code: "a".into() });
    r.send_waiting();
    assert!(r.send_problem("the grid froze").is_err());
    assert_eq!(r.waiting().len(), 1, "the written report isn't queued");
    assert!(r.sent().is_empty());
    fake.offline.store(false, Ordering::SeqCst);
    // A no doesn't stop a report the user sends.
    r.set_consent(false).unwrap();
    r.send_problem("the grid froze").unwrap();
    assert_eq!(event(&fake, 0).1["message"]["formatted"], "the grid froze");
    assert_eq!(r.sent().len(), 1);
}

#[test]
fn at_most_twenty_wait() {
    let dir = tempfile::tempdir().unwrap();
    let r = reporter(dir.path(), &Arc::new(Fake::default()));
    for i in 0..23 {
        r.record(What::Internal { code: format!("{i}") });
    }
    let waiting = r.waiting();
    assert_eq!(waiting.len(), 20);
    assert!(!waiting.iter().any(|w| w.what == What::Internal { code: "0".into() }), "the oldest go");
}

/// A process id that is surely gone.
const DEAD: u32 = 999_999_999;

fn mark(folder: &Path, pid: u32) {
    let running = folder.join("reports/running");
    fs::create_dir_all(&running).unwrap();
    fs::write(running.join(format!("{pid}.json")), format!(r#"{{"pid":{pid},"at":"2026-01-01T00:00:00Z"}}"#)).unwrap();
}

#[test]
fn a_run_that_never_quit_takes_only_function_names_from_macos() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(Fake::default());
    let r = reporter(dir.path(), &fake);
    mark(dir.path(), DEAD);
    fs::create_dir_all(dir.path().join("diagnostics")).unwrap();
    let body = serde_json::json!({
        "pid": DEAD, "faultingThread": 1, "procPath": "/Users/ada/Applications/Jnana.app",
        "threads": [{}, { "frames": [{ "symbol": "CFRelease", "sourceFile": "/Users/ada/x.c" }, { "imageOffset": 4 }, { "symbol": "jnana::draw" }] }],
    });
    fs::write(dir.path().join("diagnostics/Jnana-2026.ips"), format!("{{\"app_name\":\"Jnana\"}}\n{body}")).unwrap();
    r.begin_run();
    let text = r.crash().expect("a crash");
    assert!(text.contains("CFRelease") && text.contains("jnana::draw"));
    // The user's name is nowhere, the two random ids aside: their hex can
    // spell it.
    let mut sent: Value = serde_json::from_str(&text).unwrap();
    for random in ["event_id", "user"] {
        assert!(sent.as_object_mut().unwrap().remove(random).is_some(), "{text}");
    }
    assert!(!sent.to_string().contains("ada"), "{text}");
    r.end_run();
    // Once only: the next launch finds a clean quit.
    r.begin_run();
    assert_eq!(r.waiting().len(), 1);
}

/// One test installs the hook (it is the process's), and covers both runs.
#[test]
fn a_panic_is_written_without_its_message_and_is_a_crash_only_if_jnana_never_quit() {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(Fake::default());
    let r = reporter(dir.path(), &fake);
    r.set_consent(true).unwrap();
    jnana_report::install(r.clone());
    let secret = "SELECT card_number FROM payments";
    assert!(std::thread::spawn(move || panic!("bad slice of {secret}")).join().is_err());
    let waiting = r.waiting();
    let What::Panic { file, line, functions } = &waiting[0].what else { panic!("{waiting:?}") };
    assert!(file.as_deref().is_some_and(|f| f.ends_with("tests/report.rs") && !f.starts_with('/')), "{file:?}");
    assert!(line.is_some() && !functions.is_empty());
    assert!(!fs::read_dir(dir.path().join("reports/waiting")).unwrap().any(|f| fs::read_to_string(f.unwrap().path()).unwrap().contains("card_number")));
    r.send_waiting();
    assert!(fake.posts.lock().unwrap().is_empty(), "not sent while it may still end Jnana");

    // The next launch, the run having quit cleanly: an error, not a crash.
    r.begin_run();
    assert!(r.crash().is_none());
    r.send_waiting();
    assert_eq!(event(&fake, 0).1["tags"]["code"], "caught-panic");

    // A caught panic reports its code, not a crash.
    assert_eq!(jnana_report::caught(Fault::TerminalWarmup, || panic!("{secret}")), None::<()>);
    assert_eq!(r.waiting()[0].what, What::Internal { code: "terminal-warmup".into() });

    // A run that never quit: its panic was a crash.
    r.set_consent(false).unwrap();
    r.set_consent(true).unwrap();
    mark(dir.path(), DEAD);
    let mut report = waiting[0].clone();
    report.pid = DEAD;
    let waits = dir.path().join("reports/waiting");
    fs::create_dir_all(&waits).unwrap();
    fs::write(waits.join("x.json"), serde_json::to_string(&report).unwrap()).unwrap();
    r.begin_run();
    assert!(r.crash().is_some_and(|t| t.contains("\"level\": \"fatal\"") && !t.contains("card_number")));
}
