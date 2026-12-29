//! Updating in place (phase 26), headless: a fake `System` serves releases
//! signed with a test key, and a temporary bundle stands for Jnana.app. No
//! network, no Mac.
//!
//! Run: `cargo test -p jnana --test app update::`.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::common::*;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{AppContext as _, TestAppContext};
use jnana::restore::SavedTab;
use jnana::update::{self, Setup};
use jnana::workspace::Workspace;
use jnana::ShellCommand;
use jnana_ui::intent::Intent;
use jnana_connections::{ConnectionRegistry, SessionKey};
use jnana_db::{Link, RunHandle, SessionEvent, SessionId, SessionSnapshot, TxnId, TxnInfo, TxnOrigin, Writes};
use jnana_query::txn::{RunWrites, Transactions};
use jnana_update::{System, Version};
use ring::signature::{Ed25519KeyPair, KeyPair as _};
use sha2::{Digest as _, Sha256};

const NEW: &str = "0.1.0-alpha.18";
const OLD: &str = "0.1.0-alpha.17";

#[derive(Default)]
struct Fake {
    files: Mutex<HashMap<String, Vec<u8>>>,
    checks: AtomicUsize,
    fail_copy: AtomicBool,
    /// The zip's fetch dies part way.
    drop_zip: AtomicBool,
    opened: Mutex<Vec<PathBuf>>,
}

fn bundle(app: &Path, version: &str) -> io::Result<()> {
    fs::create_dir_all(app.join("Contents/MacOS"))?;
    fs::write(app.join("Contents/MacOS/Jnana"), version)?;
    fs::write(
        app.join("Contents/Info.plist"),
        format!("<key>CFBundleIdentifier</key><string>dev.jnana.app</string><key>CFBundleVersion</key><string>{version}</string>"),
    )
}

impl System for Fake {
    fn fetch(&self, url: &str, dest: &Path) -> io::Result<()> {
        let key = if url.starts_with("https://api.github.com/") {
            self.checks.fetch_add(1, Ordering::SeqCst);
            "list"
        } else {
            url
        };
        if key.ends_with(".zip") && self.drop_zip.load(Ordering::SeqCst) {
            return Err(io::Error::other("/usr/bin/curl: curl: (56) Recv failure: Connection reset by peer"));
        }
        let files = self.files.lock().unwrap();
        let bytes = files.get(key).ok_or_else(|| io::Error::other("curl: (6) Could not resolve host"))?;
        fs::write(dest, bytes)
    }
    fn unzip(&self, zip: &Path, into: &Path) -> io::Result<()> {
        bundle(&into.join("Jnana.app"), &fs::read_to_string(zip)?)
    }
    fn verify_signature(&self, _: &Path) -> io::Result<()> {
        Ok(())
    }
    fn copy_bundle(&self, from: &Path, to: &Path) -> io::Result<()> {
        if self.fail_copy.load(Ordering::SeqCst) {
            return Err(io::Error::other("ditto: No space left on device"));
        }
        bundle(to, &fs::read_to_string(from.join("Contents/MacOS/Jnana"))?)
    }
    fn open_after_exit(&self, _: u32, app: &Path) -> io::Result<()> {
        self.opened.lock().unwrap().push(app.to_path_buf());
        Ok(())
    }
}

fn pair() -> Ed25519KeyPair {
    Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap()
}

/// What GitHub holds: nothing newer, or `NEW` signed with the test key.
fn publish(fake: &Fake, newer: bool) {
    let mut files = fake.files.lock().unwrap();
    if !newer {
        files.insert("list".into(), b"[]".to_vec());
        return;
    }
    let zip = NEW.as_bytes().to_vec();
    let sha: String = Sha256::digest(&zip).iter().map(|b| format!("{b:02x}")).collect();
    let manifest = format!("version={NEW}\narch=arm64\nsha256={sha}\n").into_bytes();
    let name = |suffix: &str| format!("Jnana-{NEW}-macos-arm64{suffix}");
    let names = [name(".zip"), name(".update"), name(".update.sig")];
    let assets: Vec<String> = names.iter().map(|n| format!(r#"{{"name":"{n}","browser_download_url":"{n}"}}"#)).collect();
    let list = format!(r#"[{{"tag_name":"v{NEW}","html_url":"https://example.test/{NEW}","assets":[{}]}}]"#, assets.join(","));
    files.insert("list".into(), list.into_bytes());
    files.insert(names[2].clone(), pair().sign(&manifest).as_ref().to_vec());
    files.insert(names[1].clone(), manifest);
    files.insert(names[0].clone(), zip);
}

struct Rig {
    fake: Arc<Fake>,
    folder: PathBuf,
    app: PathBuf,
}

impl Rig {
    fn new(newer: bool) -> Self {
        let root = config_dir().join(format!("update-{}", uuid::Uuid::new_v4()));
        let app = root.join("Applications/Jnana.app");
        bundle(&app, OLD).unwrap();
        let fake = Arc::new(Fake::default());
        publish(&fake, newer);
        Self { fake, folder: root.join("jnana"), app }
    }

    fn setup(&self) -> Setup {
        Setup {
            system: self.fake.clone(),
            key: Some(pair().public_key().as_ref().try_into().unwrap()),
            exe: self.app.join("Contents/MacOS/Jnana"),
            folder: Some(self.folder.clone()),
            current: Version::parse(OLD).unwrap(),
            arch: Some("arm64"),
            macos: true,
            automation: false,
        }
    }

    /// The updater as `setup`, started as at launch.
    fn launch(&self, ui: &Ui, cx: &mut TestAppContext, setup: Setup) {
        ui.act(cx, move |_, cx| {
            update::configure_for_test(setup, cx);
            update::start(cx);
        });
    }

    fn checks(&self) -> usize {
        self.fake.checks.load(Ordering::SeqCst)
    }

    fn installed(&self) -> String {
        fs::read_to_string(self.app.join("Contents/MacOS/Jnana")).unwrap()
    }

    fn opened(&self) -> Vec<PathBuf> {
        self.fake.opened.lock().unwrap().clone()
    }
}

fn about(ui: &Ui, cx: &mut TestAppContext) {
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.run_command(ShellCommand::Preferences, window, cx)));
    ui.click(cx, "pref-About");
}

/// The words are drawn: as a line's text or as a row's name.
fn says(ui: &Ui, cx: &mut TestAppContext, text: &str) -> bool {
    ui.look(cx, |w, _| {
        has_visible_label(w, text) || w.find_all_by_role(gpui_kit::Role::Label).iter().any(|e| e.visible() && e.value() == Some(text))
    })
}

/// Done, and the dialog's way out played.
fn close_preferences(ui: &Ui, cx: &mut TestAppContext) {
    ui.click(cx, "pref-done");
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    ui.look(cx, |_, _| {});
}

fn there(ui: &Ui, cx: &mut TestAppContext, id: &'static str) -> bool {
    ui.look(cx, |w, _| shown(w, id))
}

/// Ready item, popover, Restart to update.
fn restart(ui: &Ui, cx: &mut TestAppContext) {
    ui.click(cx, "status-update");
    ui.click(cx, "update-ready-primary");
}

#[gpui_kit::test]
fn a_copy_that_cannot_update_asks_github_nothing_and_says_why(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let rig = Rig::new(true);
    let cases = [
        (Setup { key: None, ..rig.setup() }, "This build has no release key, so it couldn’t check that an update is genuine."),
        (Setup { automation: true, ..rig.setup() }, "The automation driver is on."),
        (Setup { exe: PathBuf::from("/x/target/debug/jnana"), ..rig.setup() }, "This is a development build, not running from Jnana.app."),
        (
            Setup { exe: PathBuf::from("/private/var/AppTranslocation/1/Jnana.app/Contents/MacOS/Jnana"), ..rig.setup() },
            "It is running from a temporary copy: it was opened from Downloads without being moved.",
        ),
    ];
    for (setup, why) in cases {
        rig.launch(&ui, cx, setup);
        ui.act(cx, |_, cx| update::updater(cx).update(cx, |u, cx| u.check_now(cx)));
        about(&ui, cx);
        assert!(says(&ui, cx, why), "{why}");
        assert!(!there(&ui, cx, "prefs-update-check") && !there(&ui, cx, "prefs-update-auto-switch"), "{why}: nothing to press");
        assert!(!there(&ui, cx, "status-update"));
        close_preferences(&ui, cx);
    }
    assert_eq!(rig.checks(), 0, "no request at all");
}

#[gpui_kit::test]
fn a_verified_download_is_offered_and_restarting_with_nothing_open_installs_it(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let rig = Rig::new(true);
    rig.launch(&ui, cx, rig.setup());
    assert!(there(&ui, cx, "status-update"));
    assert_eq!(rig.installed(), OLD, "nothing installs by itself");
    ui.click(cx, "status-update");
    assert!(says(&ui, cx, "Jnana 0.1.0-alpha.18 is ready") && says(&ui, cx, "What’s new"));
    assert!(there(&ui, cx, "update-ready-mark"), "the app's own mark leads it");
    let deciding = cx.update_window(ui.window, |_, window, cx| Workspace::user_is_deciding(&ui.workspace, window, cx)).unwrap();
    assert_eq!(deciding.map(|d| d.what).as_deref(), Some("the update popover is open"), "no agent action starts behind it");
    ui.click(cx, "update-ready-quiet");
    assert!(!there(&ui, cx, "update-ready") && there(&ui, cx, "status-update"), "Later keeps the item");
    restart(&ui, cx);
    assert!(!there(&ui, cx, "update-restart"), "nothing open: no question");
    assert_eq!(rig.installed(), NEW);
    assert_eq!(rig.opened(), std::slice::from_ref(&rig.app));
}

#[gpui_kit::test]
fn restarting_names_a_running_statement_and_cancel_changes_nothing(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.settle_connection(cx);
    let tab = ui.front(cx);
    let (handle, probe) = RunHandle::for_test(SessionId::FIRST);
    ui.act(cx, |_, cx| tab.update(cx, |t, cx| t.simulate_running(handle, false, cx)));
    let rig = Rig::new(true);
    rig.launch(&ui, cx, rig.setup());
    restart(&ui, cx);
    let title = ui.title(cx, &tab);
    assert!(says(&ui, cx, &format!("A statement is running on {}, in {title}", profile().name)));
    assert!(says(&ui, cx, "The server may still finish it."));
    ui.click(cx, "update-restart-quiet");
    assert_eq!((rig.installed().as_str(), rig.opened().len(), probe.cancels()), (OLD, 0, 0));
    assert!(there(&ui, cx, "status-update"), "still ready");
}

/// Opens the Edit schema tab `intent` asks for and gives it.
fn edit_schema(ui: &Ui, cx: &mut TestAppContext, intent: Intent) -> gpui_kit::Entity<jnana_schema::EditSchemaTab> {
    ui.act(cx, |window, cx| ui.workspace.update(cx, |ws, cx| ws.handle_intent(&intent, window, cx)));
    ui.workspace.read_with(cx, |ws, _| ws.front_edit()).expect("an Edit schema tab in front")
}

#[gpui_kit::test]
fn a_schema_draft_is_kept_over_the_restart_without_a_question(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    let tab = edit_schema(&ui, cx, Intent::NewTable { connection: id, schema: Some("public".into()) });
    cx.update(|cx| tab.update(cx, |t, cx| t.set_kept_draft(&drafted(), cx)));
    cx.run_until_parked();
    let rig = Rig::new(true);
    rig.launch(&ui, cx, rig.setup());
    restart(&ui, cx);
    assert!(!there(&ui, cx, "update-restart"), "nothing is lost: no question");
    assert_eq!(rig.installed(), NEW);
    let saved = ui.workspace.read_with(cx, |ws, cx| ws.saved_tabs_of(id, cx)).expect("open");
    assert!(
        saved.tabs.iter().any(|t| matches!(t, SavedTab::EditSchema { draft: Some(d), .. } if d.contains("couriers"))),
        "{saved:?}"
    );
}

#[gpui_kit::test]
fn restarting_names_a_schema_change_in_flight_and_stops_it_first(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let id = profile().id;
    let intent = Intent::EditSchema { connection: id, schema: "public".into(), name: "orders".into(), column: None };
    let tab = edit_schema(&ui, cx, intent);
    cx.update(|cx| tab.update(cx, |t, cx| t.simulate_applying(cx)));
    let rig = Rig::new(true);
    rig.launch(&ui, cx, rig.setup());
    restart(&ui, cx);
    assert!(says(&ui, cx, "orders is being changed"));
    ui.click(cx, "update-restart-quiet");
    assert!(tab.read_with(cx, |t, _| t.is_applying()), "Cancel keeps it running");
    assert_eq!(rig.installed(), OLD);

    restart(&ui, cx);
    ui.click(cx, "update-restart-primary");
    assert_eq!(rig.installed(), OLD, "it waits for the run to say what is left");
    cx.update(|cx| tab.update(cx, |t, cx| t.simulate_report(cx)));
    cx.executor().advance_clock(Duration::from_millis(100));
    cx.run_until_parked();
    assert_eq!(rig.installed(), NEW);
}

/// The test connection, simulated, holding one uncommitted UPDATE made by
/// the tab in front.
fn open_write(ui: &Ui, cx: &mut TestAppContext) {
    const UPDATE: &str = "UPDATE orders SET status = 'paid' WHERE id = 7";
    ui.settle_connection(cx);
    let (id, tab) = (profile().id, ui.front(cx).entity_id());
    let now = std::time::Instant::now();
    let txn = TxnId::for_test(1);
    let info = TxnInfo {
        id: txn,
        epoch: jnana_db::Epoch::FIRST,
        opened_by: TxnOrigin::Confirming,
        opened_at: now,
        last_activity: now,
        deadline: None,
        writes: Writes::for_test(vec![UPDATE.into()]),
        rows_changed: 1,
    };
    let state = SessionSnapshot { rev: 1, link: Link::Connected, txn: Some(info), running: None, latency: None, epoch: jnana_db::Epoch::FIRST, not_restored: vec![], ended: None };
    ui.act(cx, move |_, cx| {
        ConnectionRegistry::global(cx).update(cx, |c, cx| {
            c.simulate_session(id, cx);
            c.push_session_events(id, vec![SessionEvent::TxnOpened(txn), SessionEvent::State(state)], cx);
        })
    });
    ui.act(cx, move |_, cx| {
        Transactions::ensure(cx).update(cx, |t, cx| {
            let run = RunWrites { statements: vec![UPDATE.into()], marks: vec![], tab: Some(tab), by: None };
            t.record(SessionKey::first(id), run, cx)
        })
    });
}

#[gpui_kit::test]
fn an_open_write_and_running_code_are_named_and_the_write_is_still_asked_about(cx: &mut TestAppContext) {
    let ui = boot(cx);
    open_write(&ui, cx);
    ui.act(cx, |_, cx| jnana::agents::code::add_run_for_test(1, profile().id, "Claude Code", "tidy", &[], None, cx));
    let rig = Rig::new(true);
    rig.launch(&ui, cx, rig.setup());
    restart(&ui, cx);
    let title = ui.front(cx);
    let title = ui.title(cx, &title);
    assert!(says(&ui, cx, &format!("Open transaction on {}, in {title}", profile().name)));
    assert!(says(&ui, cx, "You’ll be asked to commit or roll back."));
    assert!(says(&ui, cx, &format!("Claude Code is running code on {}", profile().name)));
    ui.click(cx, "update-restart-primary");
    assert!(!there(&ui, cx, "update-restart"));
    assert!(there(&ui, cx, "tx-guard-body"), "Quit's own question follows");
    ui.click(cx, "tx-guard-cancel");
    assert_eq!((rig.installed().as_str(), rig.opened().len()), (OLD, 0), "Cancel keeps the transaction and installs nothing");
    assert!(cx.update(|cx| Transactions::ensure(cx).read(cx).uncommitted(SessionKey::first(profile().id)).is_some()));
}

#[gpui_kit::test]
fn a_failed_install_says_so_and_jnana_stays(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let rig = Rig::new(true);
    rig.fake.fail_copy.store(true, Ordering::SeqCst);
    rig.launch(&ui, cx, rig.setup());
    restart(&ui, cx);
    assert!(says(&ui, cx, "The update wasn’t installed"));
    assert_eq!((rig.installed().as_str(), rig.opened().len()), (OLD, 0));
    ui.click(cx, "update-said-quiet");
    about(&ui, cx);
    assert!(says(&ui, cx, "0.1.0-alpha.18 wasn’t installed"));
    assert!(there(&ui, cx, "prefs-update-restart"), "it can be tried again");
}

/// The download shows where "Update ready" will: its share of the size the
/// release lists as the file grows, then that it is being checked.
#[gpui_kit::test]
fn a_download_shows_how_far_it_is_and_then_that_it_is_checked(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let rig = Rig::new(false);
    let checking = cx.update(|cx| {
        update::configure_for_test(rig.setup(), cx);
        update::updater(cx).update(cx, |u, cx| u.hold_download_for_test(Version::parse(NEW).unwrap(), Some(42_700_000), cx))
    });
    let dir = rig.folder.join("updates").join(NEW);
    fs::create_dir_all(&dir).unwrap();
    let arrive = |cx: &mut TestAppContext, bytes: usize| {
        fs::write(dir.join("Jnana.zip"), vec![0; bytes]).unwrap();
        cx.executor().advance_clock(Duration::from_millis(300));
        cx.run_until_parked();
    };
    let named = |cx: &mut TestAppContext, id: &'static str| ui.look(cx, |w, _| w.find(id).label().map(str::to_string));
    arrive(cx, 18_400_000);
    assert_eq!(named(cx, "status-update").as_deref(), Some("Downloading 43%"));
    assert_eq!(named(cx, "status-update-bar").as_deref(), Some("Downloading 43%"));
    ui.click(cx, "status-update");
    assert!(says(&ui, cx, "18.4 of 42.7 MB") && says(&ui, cx, "Nothing installs until you restart to update.") && says(&ui, cx, "What’s new"));
    assert!(there(&ui, cx, "update-progress-progress"));
    arrive(cx, 42_700_000);
    assert!(says(&ui, cx, "42.7 of 42.7 MB"), "the open popover follows");

    checking.store(true, Ordering::SeqCst);
    arrive(cx, 42_700_000);
    assert_eq!(named(cx, "status-update").as_deref(), Some("Checking update"));
    assert!(says(&ui, cx, "Its signature and contents, before it can be installed."));
    about(&ui, cx);
    assert!(says(&ui, cx, "Checking Jnana 0.1.0-alpha.18…") && says(&ui, cx, "Downloaded. Checking it before it can be installed."));
    assert!(there(&ui, cx, "prefs-update-bar") && !there(&ui, cx, "prefs-update-check"));
}

#[gpui_kit::test]
fn a_download_of_unknown_size_counts_what_arrived(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let rig = Rig::new(false);
    cx.update(|cx| {
        update::configure_for_test(rig.setup(), cx);
        update::updater(cx).update(cx, |u, cx| u.hold_download_for_test(Version::parse(NEW).unwrap(), None, cx));
    });
    let dir = rig.folder.join("updates").join(NEW);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("Jnana.zip"), vec![0; 18_400_000]).unwrap();
    cx.executor().advance_clock(Duration::from_millis(300));
    cx.run_until_parked();
    assert_eq!(ui.look(cx, |w, _| w.find("status-update").label().map(str::to_string)).as_deref(), Some("Downloading"));
    about(&ui, cx);
    assert!(says(&ui, cx, "Downloading Jnana 0.1.0-alpha.18…"));
    assert!(says(&ui, cx, "18.4 MB so far. Nothing installs until you restart to update."));
}

#[gpui_kit::test]
fn a_download_that_drops_says_so_and_can_be_tried_again(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let rig = Rig::new(true);
    rig.fake.drop_zip.store(true, Ordering::SeqCst);
    rig.launch(&ui, cx, rig.setup());
    assert_eq!(ui.look(cx, |w, _| w.find("status-update").label().map(str::to_string)).as_deref(), Some("Update failed"));
    about(&ui, cx);
    assert!(says(&ui, cx, "0.1.0-alpha.18 didn’t download"));
    close_preferences(&ui, cx);
    ui.click(cx, "status-update");
    assert!(says(&ui, cx, "0.1.0-alpha.18 didn’t download"));
    assert!(says(&ui, cx, "The connection was lost. You still have 0.1.0-alpha.17."));
    rig.fake.drop_zip.store(false, Ordering::SeqCst);
    ui.click(cx, "update-failed-primary");
    assert!(!there(&ui, cx, "update-failed"));
    assert_eq!(rig.checks(), 2);
    ui.click(cx, "status-update");
    assert!(says(&ui, cx, "Jnana 0.1.0-alpha.18 is ready"));
}

#[gpui_kit::test]
fn preferences_restarts_into_a_ready_update(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let rig = Rig::new(true);
    rig.launch(&ui, cx, rig.setup());
    about(&ui, cx);
    assert!(says(&ui, cx, "Downloaded and checked. You have 0.1.0-alpha.17."));
    ui.click(cx, "prefs-update-restart");
    assert_eq!(rig.installed(), NEW);
}

#[gpui_kit::test]
fn what_was_not_checked_or_failed_is_said_as_it_is(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let rig = Rig::new(false);
    rig.fake.files.lock().unwrap().clear();
    rig.launch(&ui, cx, rig.setup());
    about(&ui, cx);
    assert!(says(&ui, cx, "Couldn’t check for updates"));
    assert!(says(&ui, cx, "api.github.com couldn’t be reached. No check has succeeded yet."));
    publish(&rig.fake, false);
    ui.click(cx, "prefs-update-check");
    assert!(says(&ui, cx, "Jnana 0.1.0-alpha.17 is up to date"));
    publish(&rig.fake, true);
    rig.fake.files.lock().unwrap().insert(format!("Jnana-{NEW}-macos-arm64.update.sig"), vec![0; 64]);
    ui.click(cx, "prefs-update-check");
    assert!(says(&ui, cx, "0.1.0-alpha.18 failed its check and wasn’t installed"));
    assert!(says(&ui, cx, "Its signature doesn’t match Jnana’s key. The download was deleted; you still have 0.1.0-alpha.17."));
    assert!(!there(&ui, cx, "status-update"));
}

#[gpui_kit::test]
fn checks_run_at_launch_and_daily_and_the_switch_stops_them_for_good(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let rig = Rig::new(false);
    rig.launch(&ui, cx, rig.setup());
    assert_eq!(rig.checks(), 1, "at launch");
    cx.executor().advance_clock(Duration::from_secs(2 * 60 * 60));
    cx.run_until_parked();
    assert_eq!(rig.checks(), 1, "not again the same day");
    cx.executor().advance_clock(Duration::from_secs(25 * 60 * 60));
    cx.run_until_parked();
    assert_eq!(rig.checks(), 2, "a day later");
    about(&ui, cx);
    ui.click(cx, "prefs-update-auto-switch");
    cx.executor().advance_clock(Duration::from_secs(48 * 60 * 60));
    cx.run_until_parked();
    assert_eq!(rig.checks(), 2, "off");
    close_preferences(&ui, cx);
    // The next launch keeps both the switch and the time.
    rig.launch(&ui, cx, rig.setup());
    assert_eq!(rig.checks(), 2);
    about(&ui, cx);
    assert!(says(&ui, cx, "No newer version when last checked"), "not called current: this run checked nothing");
    assert!(says(&ui, cx, "Off. Check now still works."));
    ui.click(cx, "prefs-update-check");
    assert_eq!(rig.checks(), 3);
}

#[gpui_kit::test]
fn the_palette_checks_and_shows_about(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let rig = Rig::new(false);
    ui.act(cx, |_, cx| update::configure_for_test(rig.setup(), cx));
    ui.press(cx, "secondary-k");
    ui.type_text(cx, ">check for updates");
    ui.press(cx, "enter");
    assert_eq!(rig.checks(), 1);
    assert!(says(&ui, cx, "Jnana 0.1.0-alpha.17 is up to date"));
}
