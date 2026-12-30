//! Headless UI tests of the connection dialog: New opening on its page, the
//! Address line, the result band, a connection's steps, the environment,
//! focus, the smallest window, names for a screen reader, the engine switch,
//! Edit, Duplicate and the other pages. No test reaches a server.

use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use gpui_kit::component::WindowExt as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Styled as _, ClipboardItem, Context, Entity, IntoElement, Render, TestAppContext, Window,
    WindowBounds, WindowOptions, div, px, size,
};
use jnana_db::{ConnectionProfile, Engine, Environment, ReconnectMode, SshTunnel, TlsMode};

use super::logic::{LogFix, Page};
use super::{Attempt, ConnectionDialog, Kind, Mode, Origin, Row, RowState, Section, Step, open_for_test};
use crate::{ConnectionRegistry, ProfileStore};
use crate::core_api::{ConnectError, ConnectErrorKind, Fix, Stage, StageState};

struct Blank;

impl Render for Blank {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full()
    }
}

fn setup(cx: &mut TestAppContext) -> AnyWindowHandle {
    setup_sized(cx, 1440., 900.)
}

fn setup_sized(cx: &mut TestAppContext, width: f32, height: f32) -> AnyWindowHandle {
    static CONFIG: OnceLock<PathBuf> = OnceLock::new();
    CONFIG.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("jnana-dialog-tests-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).expect("create a temp folder");
        // SAFETY: set once, before any App of this process reads them.
        unsafe {
            std::env::set_var("JNANA_CONFIG_DIR", &dir);
            std::env::set_var("JNANA_NO_KEYCHAIN", "1");
            std::env::set_var("JNANA_NO_DISCOVERY", "1");
            std::env::set_var("TNS_ADMIN", &dir);
        }
        dir
    });
    cx.update(|cx| {
        gpui_kit::init(cx);
        jnana_ui::init(cx);
        // No store and nothing restored: no test reaches a server or the disk.
        crate::model::init_for_test(cx);
        super::bind_keys(cx);
        cx.set_reduce_motion(true);
    });
    let (handle, _) = cx.update(|cx| {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(Default::default(), size(px(width), px(height))))),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |_, cx| cx.new(|_| Blank)).expect("open the test window")
    });
    handle.into()
}

fn open(cx: &mut TestAppContext, mode: Mode) -> (AnyWindowHandle, Entity<ConnectionDialog>) {
    let window = setup(cx);
    let view = open_in(cx, window, mode);
    (window, view)
}

fn open_in(cx: &mut TestAppContext, window: AnyWindowHandle, mode: Mode) -> Entity<ConnectionDialog> {
    let view = cx.update_window(window, |_, window, cx| open_for_test(mode, window, cx)).unwrap();
    cx.run_until_parked();
    view
}

fn act(cx: &mut TestAppContext, window: AnyWindowHandle, f: impl FnOnce(&mut Window, &mut gpui_kit::App)) {
    cx.update_window(window, |_, window, cx| f(window, cx)).unwrap();
    cx.run_until_parked();
}

fn look<R>(cx: &mut TestAppContext, window: AnyWindowHandle, f: impl FnOnce(&mut Window, &mut gpui_kit::App) -> R) -> R {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        f(window, cx)
    })
    .unwrap()
}

type Field = fn(&ConnectionDialog) -> &Entity<gpui_kit::component::input::InputState>;

fn value(cx: &mut TestAppContext, view: &Entity<ConnectionDialog>, f: Field) -> String {
    view.read_with(cx, |d, cx| f(d).read(cx).value().to_string())
}

/// Types `text` into one of the form's fields.
fn type_in(cx: &mut TestAppContext, window: AnyWindowHandle, view: &Entity<ConnectionDialog>, field: Field, text: &str) {
    act(cx, window, |window, cx| {
        let input = field(view.read(cx)).clone();
        input.update(cx, |s, cx| s.set_value(text.to_string(), window, cx));
    });
}

/// [`type_in`], then what a keystroke's Change does (`set_value` sends no
/// Change event, so the host's environment guess wouldn't run).
fn typed(cx: &mut TestAppContext, window: AnyWindowHandle, view: &Entity<ConnectionDialog>, field: Field, text: &str) {
    type_in(cx, window, view, field, text);
    act(cx, window, |_, cx| view.update(cx, |d, cx| d.on_field_changed(cx)));
}

/// Pastes `text` into the element `id`, as a user would.
fn paste_into(cx: &mut TestAppContext, window: AnyWindowHandle, id: &'static str, text: &str) {
    cx.write_to_clipboard(ClipboardItem::new_string(text.into()));
    act(cx, window, |window, cx| {
        window.render_frame(cx);
        window.click(id, cx);
    });
    act(cx, window, |window, cx| window.press("secondary-v", cx));
}

/// What the form would save, as Connect reads it.
fn collected(cx: &mut TestAppContext, view: &Entity<ConnectionDialog>) -> ConnectionProfile {
    view.read_with(cx, |d, cx| d.collect(cx).map_err(|(_, e)| e).expect("the form reads"))
}

fn saved(cx: &mut TestAppContext, name: &str) -> ConnectionProfile {
    let mut p = ConnectionProfile::new(Engine::Postgres);
    p.name = name.into();
    p.host = "db.internal".into();
    p.database = "shop".into();
    p.user = "nfs_ops".into();
    p.password = "secretpw".into();
    p.tls_mode = TlsMode::VerifyFull;
    p.ssh = Some(SshTunnel::new("bastion.nfs.internal", "deploy"));
    store(cx, &p);
    p
}

fn store(cx: &mut TestAppContext, p: &ConnectionProfile) {
    let saved = p.clone();
    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.save(saved, cx)));
}

/// A connect that fails as `kind` at `stage`, as core reports it.
fn fail(cx: &mut TestAppContext, window: AnyWindowHandle, view: &Entity<ConnectionDialog>, stage: Stage, kind: ConnectErrorKind, title: &str) {
    let profile = collected(cx, view);
    act(cx, window, |_, cx| {
        view.update(cx, |d, cx| {
            let rows = crate::core_api::stages(&profile).into_iter().map(|stage| Row { stage, state: None }).collect();
            d.attempt = Attempt::Running { rows, test_only: false, started: Instant::now() };
            let error = ConnectError { stage, kind, title: title.into(), hint: "What to do.".into(), message: "verbatim".into(), fix: None, by: Default::default() };
            d.finish_connect(profile.clone(), Err(error), std::time::Duration::from_secs(5), cx);
        })
    });
}

fn unreachable(cx: &mut TestAppContext, window: AnyWindowHandle, view: &Entity<ConnectionDialog>) {
    fail(cx, window, view, Stage::Reach { host: "db.example.com".into(), port: 5432 }, ConnectErrorKind::Unreachable, "Can’t reach db.example.com:5432.");
}

// 1. New opens straight on the page.

#[gpui_kit::test]
fn new_opens_on_the_page_with_everything_the_start_step_offered(cx: &mut TestAppContext) {
    let (window, view) = open(cx, Mode::New);
    view.read_with(cx, |d, _| {
        assert_eq!(d.step, Step::Form);
        assert_eq!(d.profile.engine, Engine::Postgres);
    });
    look(cx, window, |window, _| {
        for id in ["address-input", "host", "port", "database", "user", "password", "name", "group", "read-only", "find-on-computer", "test-only", "connect", "cancel", "more"] {
            assert!(window.try_find(id).is_some(), "{id} is shown");
        }
        assert!(window.try_find("back").is_none(), "no step to go back to");
        assert_eq!(window.find("host").focused(), Some(true));
    });
    act(cx, window, |window, cx| window.within("engine").click(2usize, cx));
    assert_eq!(view.read_with(cx, |d, _| d.profile.engine), Engine::Oracle);
}

#[gpui_kit::test]
fn find_on_this_computer_takes_the_forms_place_and_esc_returns(cx: &mut TestAppContext) {
    let (window, view) = open(cx, Mode::New);
    act(cx, window, |window, cx| window.click("find-on-computer", cx));
    look(cx, window, |window, _| {
        // The panel itself isn't in the test tree; its words are.
        assert!(window.try_find("local-off-note").is_some(), "looking is off in tests, and says so");
        assert!(window.try_find("host").is_none() && window.try_find("connect").is_none());
        assert_eq!(window.find("off-manual").focused(), Some(true), "focus is in the list");
    });
    act(cx, window, |window, cx| window.press("escape", cx));
    assert!(!view.read_with(cx, |d, _| d.finding));
    assert_eq!(look(cx, window, |window, _| window.find("find-on-computer").focused()), Some(true), "back on the button that opened it");
    assert!(look(cx, window, |window, cx| window.has_active_dialog(cx)), "Esc left the list, not the dialog");
    act(cx, window, |window, cx| window.press("escape", cx));
    assert!(!look(cx, window, |window, cx| window.has_active_dialog(cx)));
}

// 2. The Address line.

#[gpui_kit::test]
fn a_string_pasted_into_the_address_line_fills_the_fields_and_hides_the_password(cx: &mut TestAppContext) {
    let (window, view) = open(cx, Mode::New);
    paste_into(cx, window, "address-input", "postgres://app:s3cret@db.example.com:5433/shop?sslmode=require");
    let p = collected(cx, &view);
    assert_eq!((p.host.as_str(), p.port, p.database.as_str(), p.user.as_str(), p.password.as_str()), ("db.example.com", 5433, "shop", "app", "s3cret"));
    assert_eq!(p.tls_mode, TlsMode::Require);
    let line = value(cx, &view, |d| &d.inputs.address);
    assert!(line.contains("app:••••@") && !line.contains("s3cret"), "{line}");
    // Editing a field rewrites the line; the password typed stays.
    act(cx, window, |window, cx| window.click("host", cx));
    typed(cx, window, &view, |d| &d.inputs.host, "db2.example.com");
    look(cx, window, |_, _| {});
    let line = value(cx, &view, |d| &d.inputs.address);
    assert!(line.contains("db2.example.com:5433") && !line.contains("s3cret"), "{line}");
    assert_eq!(collected(cx, &view).password, "s3cret");
    act(cx, window, |window, cx| window.click("address-copy", cx));
    let copied = cx.update(|cx| cx.read_from_clipboard().and_then(|c| c.text())).expect("copied");
    assert!(copied.contains("db2.example.com") && !copied.contains("s3cret") && !copied.contains('•'), "{copied}");
}

#[gpui_kit::test]
fn a_string_that_cant_be_read_says_why_changes_nothing_and_hides_its_password(cx: &mut TestAppContext) {
    let (window, view) = open(cx, Mode::New);
    typed(cx, window, &view, |d| &d.inputs.database, "kept");
    paste_into(cx, window, "address-input", "sqlite://app:s3cret@db/shop");
    view.read_with(cx, |d, _| assert!(d.address_error.is_some()));
    assert_eq!(value(cx, &view, |d| &d.inputs.database), "kept");
    assert_eq!(value(cx, &view, |d| &d.inputs.host), "");
    assert_eq!(shown(cx, window, "address-input"), None, "masked: the tree holds none of it");
    look(cx, window, |window, _| {
        assert!(window.try_find("result-error").is_some(), "the band says why");
        assert!(window.find("result-band").label().is_some_and(|l| !l.contains("s3cret")));
    });
}

/// What the accessibility tree holds of the field `id` (nothing while masked).
fn shown(cx: &mut TestAppContext, window: AnyWindowHandle, id: &'static str) -> Option<String> {
    look(cx, window, |window, _| window.find(id).value().map(str::to_string))
}

/// Types `text` into the focused field one key at a time, looking after each.
fn key_by_key(cx: &mut TestAppContext, window: AnyWindowHandle, text: &str, mut after: impl FnMut(&mut TestAppContext, &str)) {
    for (at, ch) in text.char_indices() {
        cx.simulate_input(window, &ch.to_string());
        cx.run_until_parked();
        after(cx, &text[..at + ch.len_utf8()]);
    }
}

/// A URL typed by hand is read when the line is left, never rewritten under
/// the caret, and its password is never in the tree, the clipboard or an undo.
#[gpui_kit::test]
fn a_typed_url_is_read_when_left_and_never_shows_its_password(cx: &mut TestAppContext) {
    let (window, view) = open(cx, Mode::New);
    act(cx, window, |window, cx| {
        window.render_frame(cx);
        window.click("address-input", cx);
    });
    let text = "postgres://kavi:s3cretword@db.example.test:6543/ledger";
    let secret = text.find("s3cretword").expect("the password");
    key_by_key(cx, window, text, |cx, typed| {
        let line = shown(cx, window, "address-input");
        assert!(typed.len() <= secret || line.is_none(), "{typed}: {line:?}");
        assert_eq!(value(cx, &view, |d| &d.inputs.host), "", "nothing is read while typing");
        assert_eq!(value(cx, &view, |d| &d.inputs.address), typed, "nothing is rewritten under the caret");
    });
    act(cx, window, |window, cx| window.press("backspace", cx));
    act(cx, window, |window, cx| window.press("secondary-z", cx));
    assert_eq!(shown(cx, window, "address-input"), None, "undo brings it back masked");
    cx.write_to_clipboard(ClipboardItem::new_string("before".into()));
    act(cx, window, |window, cx| window.press("secondary-a", cx));
    act(cx, window, |window, cx| window.press("secondary-c", cx));
    let copied = cx.update(|cx| cx.read_from_clipboard().and_then(|c| c.text()));
    assert_eq!(copied.as_deref(), Some("before"), "a masked field gives nothing to copy");
    act(cx, window, |window, cx| window.press("tab", cx));
    look(cx, window, |_, _| {});
    let p = collected(cx, &view);
    assert_eq!((p.host.as_str(), p.port, p.database.as_str(), p.user.as_str(), p.password.as_str()), ("db.example.test", 6543, "ledger", "kavi", "s3cretword"));
    let line = shown(cx, window, "address-input").expect("Jnana's own line is shown");
    assert!(line.contains("kavi:••••@db.example.test:6543/ledger") && !line.contains("s3cret"), "{line}");
}

/// New, the Address line clicked and `text` typed into it, not yet read.
fn address_typed(cx: &mut TestAppContext, window: AnyWindowHandle, text: &str) -> Entity<ConnectionDialog> {
    let view = open_in(cx, window, Mode::New);
    act(cx, window, |window, cx| {
        window.render_frame(cx);
        window.click("address-input", cx);
    });
    key_by_key(cx, window, text, |_, _| {});
    assert_eq!(value(cx, &view, |d| &d.inputs.host), "", "not read yet");
    view
}

const TYPED: &str = "postgres://kavi:s3cretword@db.example.test:6543/ledger";

/// The line is read when something else is clicked: a field, or a page.
#[gpui_kit::test]
fn a_typed_line_is_read_on_a_click_elsewhere(cx: &mut TestAppContext) {
    let window = setup(cx);
    for id in ["user", "page-safety"] {
        let view = address_typed(cx, window, TYPED);
        act(cx, window, |window, cx| window.click(id, cx));
        look(cx, window, |_, _| {});
        assert_eq!(value(cx, &view, |d| &d.inputs.host), "db.example.test", "{id}");
        assert_eq!(value(cx, &view, |d| &d.inputs.user), "kavi", "{id}");
        act(cx, window, |window, cx| window.close_dialog(cx));
    }
}

/// Test right after typing reads the line first: it tries what was typed, and
/// a line that can't be read says why in place of "no host".
#[gpui_kit::test]
fn test_reads_the_typed_line_first(cx: &mut TestAppContext) {
    let window = setup(cx);
    let view = address_typed(cx, window, TYPED);
    act(cx, window, |window, cx| {
        window.click("test-only", cx);
        view.update(cx, |d, cx| {
            assert!(matches!(d.attempt, Attempt::Running { test_only: true, .. }));
            d.cancel_connect(cx);
        });
    });
    assert_eq!(value(cx, &view, |d| &d.inputs.host), "db.example.test");
    act(cx, window, |window, cx| window.close_dialog(cx));

    let view = address_typed(cx, window, "sqlite://app:s3cretword@db/shop");
    act(cx, window, |window, cx| window.click("test-only", cx));
    view.read_with(cx, |d, _| {
        assert!(matches!(d.attempt, Attempt::Idle), "nothing started");
        assert!(d.address_error.is_some() && d.field_error.is_none(), "its own reason, not a missing host");
    });
    assert_eq!(shown(cx, window, "address-input"), None, "still masked");
    look(cx, window, |window, _| assert!(window.find("result-band").label().is_some_and(|l| !l.contains("s3cret"))));
}

/// A password that starts with "/" goes to the password, never to a field
/// that shows it.
#[gpui_kit::test]
fn a_typed_password_beginning_with_a_slash_is_read_whole(cx: &mut TestAppContext) {
    let window = setup(cx);
    let view = address_typed(cx, window, "postgres://kavi:/s3cret@db.example.test/ledger");
    act(cx, window, |window, cx| window.click("user", cx));
    look(cx, window, |_, _| {});
    let p = collected(cx, &view);
    assert_eq!((p.host.as_str(), p.database.as_str(), p.user.as_str(), p.password.as_str()), ("db.example.test", "ledger", "kavi", "/s3cret"));
    let line = shown(cx, window, "address-input").expect("Jnana's own line");
    assert!(!line.contains("s3cret"), "{line}");
}

/// Types `text` into Host, which has the focus on New.
fn host_typed(cx: &mut TestAppContext, window: AnyWindowHandle, text: &str) -> Entity<ConnectionDialog> {
    let view = open_in(cx, window, Mode::New);
    look(cx, window, |_, _| {});
    key_by_key(cx, window, text, |_, _| {});
    view
}

/// "host:port" typed into Host shows in Port as soon as Host is left, and
/// before Test uses it.
#[gpui_kit::test]
fn a_port_typed_in_host_moves_to_port(cx: &mut TestAppContext) {
    let window = setup(cx);
    for id in ["user", "test-only", "page-safety"] {
        let view = host_typed(cx, window, "db.example.test:6543");
        assert_eq!(value(cx, &view, |d| &d.inputs.port), "", "not split while typing");
        act(cx, window, |window, cx| {
            window.click(id, cx);
            view.update(cx, |d, cx| d.cancel_connect(cx));
        });
        look(cx, window, |_, _| {});
        assert_eq!(value(cx, &view, |d| &d.inputs.host), "db.example.test", "{id}");
        assert_eq!(value(cx, &view, |d| &d.inputs.port), "6543", "{id}");
        act(cx, window, |window, cx| window.close_dialog(cx));
    }
}

/// Stop says where the connect was, and claims no failure.
#[gpui_kit::test]
fn stop_says_at_which_step_it_stopped(cx: &mut TestAppContext) {
    let window = setup(cx);
    let view = host_typed(cx, window, "db.example.com");
    under_way(cx, window, &view, vec![done(12, ""), done(9, "Encrypted"), StageState::Running]);
    act(cx, window, |window, cx| window.click("stop", cx));
    let said = line(cx, window, "result-band").expect("the band says it");
    assert!(said.starts_with("Stopped at Sign in as ") && said.contains(", after "), "{said}");
    look(cx, window, |window, _| {
        assert!(window.try_find("connection-log").is_none() && window.try_find("page-connection-dot").is_none());
    });
    typed(cx, window, &view, |d| &d.inputs.host, "db2.example.com");
    look(cx, window, |window, _| assert!(window.try_find("stopped-line").is_none()));
}

/// The same for the libpq form, a command line and Oracle's `user/password@`,
/// finished or not.
#[gpui_kit::test]
fn a_password_typed_in_any_form_never_shows(cx: &mut TestAppContext) {
    let window = setup(cx);
    for text in ["host=db.example.com user=app password=s3cretword", "mysql -h db.example.com -u app -ps3cretword", "app/s3cretword@db.example.com:1521/x", "kavi:s3cretword"] {
        open_in(cx, window, Mode::New);
        act(cx, window, |window, cx| {
            window.render_frame(cx);
            window.click("address-input", cx);
        });
        let secret = text.find("s3cretword").expect("the password");
        key_by_key(cx, window, text, |cx, typed| {
            let line = shown(cx, window, "address-input");
            assert!(typed.len() <= secret || line.is_none(), "{typed}: {line:?}");
        });
        act(cx, window, |window, cx| window.close_dialog(cx));
    }
}

/// A test offered a fix is retried as a test, and saves nothing.
#[gpui_kit::test]
fn a_fixs_retry_of_a_test_stays_a_test(cx: &mut TestAppContext) {
    let (window, view) = open(cx, Mode::New);
    type_in(cx, window, &view, |d| &d.inputs.host, "127.0.0.1");
    let profile = collected(cx, &view);
    act(cx, window, |window, cx| {
        view.update(cx, |d, cx| {
            let rows = crate::core_api::stages(&profile).into_iter().map(|stage| Row { stage, state: None }).collect();
            d.attempt = Attempt::Running { rows, test_only: true, started: Instant::now() };
            let error = ConnectError {
                stage: Stage::Reach { host: "127.0.0.1".into(), port: 5432 },
                kind: ConnectErrorKind::PortClosed { suggest_port: Some(1) },
                title: "Nothing answers.".into(),
                hint: "Another port answers.".into(),
                message: "refused".into(),
                fix: Some(Fix::UsePort(1)),
                by: Default::default(),
            };
            d.finish_connect(profile.clone(), Err(error), std::time::Duration::from_secs(1), cx);
            d.apply_fix(LogFix::Core(Fix::UsePort(1)), window, cx);
            assert!(matches!(d.attempt, Attempt::Running { test_only: true, .. }), "still a test");
            d.cancel_connect(cx);
        })
    });
    assert_eq!(cx.update(|cx| ProfileStore::global(cx).read(cx).profiles().len()), 0);
}

/// No connect saves a second copy of a saved connection without the question.
#[gpui_kit::test]
fn a_connect_that_would_save_a_twin_asks_first(cx: &mut TestAppContext) {
    let (window, view) = open(cx, Mode::New);
    saved_oracle(cx, "Local Oracle");
    act(cx, window, |window, cx| view.update(cx, |d, cx| d.paste_text("oracle://app@localhost:1521/FREEPDB1", window, cx)));
    act(cx, window, |window, cx| view.update(cx, |d, cx| d.connect(false, window, cx)));
    view.read_with(cx, |d, _| assert!(matches!(d.attempt, Attempt::Idle), "nothing started"));
    look(cx, window, |window, _| {
        assert!(window.try_find("twin-line").is_some() && window.try_find("test-only").is_some(), "Test stays: it saves nothing");
    });
    assert_eq!(cx.update(|cx| ProfileStore::global(cx).read(cx).profiles().len()), 1);
}

#[gpui_kit::test]
fn a_string_pasted_into_the_empty_forms_host_reads_as_one(cx: &mut TestAppContext) {
    let (window, view) = open(cx, Mode::New);
    paste_into(cx, window, "host", "mysql -h 10.0.4.12 -P 3307 -u legacy crm");
    assert_eq!(view.read_with(cx, |d, _| d.profile.engine), Engine::MySql);
    assert_eq!(value(cx, &view, |d| &d.inputs.host), "10.0.4.12");
    assert_eq!(value(cx, &view, |d| &d.inputs.port), "3307");
    assert_eq!(value(cx, &view, |d| &d.inputs.database), "crm");
}

#[gpui_kit::test]
fn a_string_from_the_start_view_fills_the_form_and_leaves_the_password(cx: &mut TestAppContext) {
    let (window, view) = open(cx, Mode::New);
    act(cx, window, |window, cx| {
        view.update(cx, |d, cx| d.paste_text("postgres://jnana@db.example.com:5432/shop?sslmode=require", window, cx))
    });
    view.read_with(cx, |d, _| {
        assert_eq!(d.origin, Origin::Paste);
        assert_eq!(d.profile.tls_mode, TlsMode::Require);
    });
    assert_eq!(value(cx, &view, |d| &d.inputs.host), "db.example.com");
    assert_eq!(value(cx, &view, |d| &d.inputs.port), "5432");
    look(cx, window, |window, _| {
        assert_eq!(window.find("password").focused(), Some(true), "only the password is left");
        assert!(window.try_find("filled-note").is_some());
    });
}

// 3. The steps of a connection.

/// New with a server and a sign-in typed.
fn filled(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<ConnectionDialog>) {
    let (window, view) = open(cx, Mode::New);
    type_in(cx, window, &view, |d| &d.inputs.host, "db.example.com");
    type_in(cx, window, &view, |d| &d.inputs.user, "app");
    type_in(cx, window, &view, |d| &d.inputs.database, "shop");
    (window, view)
}

/// A test under way whose first steps came to `reported`, in the order of the
/// planned steps.
fn under_way(cx: &mut TestAppContext, window: AnyWindowHandle, view: &Entity<ConnectionDialog>, reported: Vec<StageState>) -> ConnectionProfile {
    let profile = collected(cx, view);
    let planned = crate::core_api::stages(&profile);
    act(cx, window, |_, cx| {
        view.update(cx, |d, cx| {
            let rows = planned.iter().cloned().map(|stage| Row { stage, state: None }).collect();
            d.attempt = Attempt::Running { rows, test_only: true, started: Instant::now() };
            for (stage, state) in planned.iter().cloned().zip(reported) {
                d.on_stage(stage, state, cx);
            }
            cx.notify();
        })
    });
    profile
}

/// [`under_way`], then the step at `at` fails as `kind`.
fn failed_at(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    view: &Entity<ConnectionDialog>,
    before: Vec<StageState>,
    at: usize,
    kind: ConnectErrorKind,
    message: &str,
) {
    let fix = match &kind {
        ConnectErrorKind::TlsRequired => Some(Fix::EnableTls),
        ConnectErrorKind::TunnelFailed { .. } => Some(Fix::EditSsh),
        _ => None,
    };
    let profile = under_way(cx, window, view, before);
    let stage = crate::core_api::stages(&profile)[at].clone();
    let error = ConnectError { stage, kind, title: "It failed.".into(), hint: "What to do.".into(), message: message.into(), fix, by: Default::default() };
    act(cx, window, |_, cx| view.update(cx, |d, cx| d.finish_connect(profile.clone(), Err(error), Duration::from_millis(52), cx)));
}

fn done(ms: u64, detail: &str) -> StageState {
    StageState::Done { elapsed: Duration::from_millis(ms), detail: detail.into() }
}

fn line(cx: &mut TestAppContext, window: AnyWindowHandle, id: &'static str) -> Option<String> {
    look(cx, window, |window, _| window.try_find(id).and_then(|e| e.label().map(str::to_string)))
}

/// A program that runs on without a way through says what it may want, with
/// its own words; a changed key shows both fingerprints and offers nothing.
#[gpui_kit::test]
fn a_slow_program_and_a_changed_key_say_what_they_are(cx: &mut TestAppContext) {
    let (window, view) = filled(cx);
    act(cx, window, |_, cx| {
        view.update(cx, |d, cx| {
            d.ssh_on = true;
            d.show_page(super::logic::Page::Ssh, cx);
            let profile = d.preview_profile(cx);
            d.tunnel.begin(profile);
            let state = jnana_db::SshStepState::Running { said: Some("A browser window should have opened".into()) };
            d.tunnel_progressed(vec![jnana_db::SshStep { label: "Run cloudflared".into(), state }], cx);
        })
    });
    let help = |cx: &mut TestAppContext| look(cx, window, |window, _| window.try_find("route-0-help").is_some());
    assert!(!help(cx), "not at once");
    for _ in 0..6 {
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
    }
    assert!(help(cx));

    act(cx, window, |_, cx| {
        jnana_db_changed(cx);
        view.update(cx, |d, cx| {
            d.tunnel.ended(false);
            cx.notify();
        })
    });
    // The list has no element of its own: its words do.
    look(cx, window, |window, _| {
        assert_eq!(window.find("ssh-changed-keys-value-0").value(), Some("SHA256:old"));
        assert_eq!(window.find("ssh-changed-keys-value-1").value(), Some("SHA256:new"));
    });
}

fn jnana_db_changed(cx: &mut gpui_kit::App) {
    let changed = std::rc::Rc::new(|_| {
        Some(jnana_db::SshChangedKey {
            host: "bastion.example.com".into(),
            file: "/home/dana/.ssh/known_hosts".into(),
            line: 12,
            recorded: "SHA256:old".into(),
            shown: "SHA256:new".into(),
        })
    });
    crate::ssh_asks::SshAsks::global(cx).update(cx, |asks, cx| asks.stand_in_changed(changed, cx));
}

/// The SSH page's test, its results said by hand: the head, the steps under
/// the switch, and Hide steps.
#[gpui_kit::test]
fn a_tunnel_test_says_how_it_ended_under_the_switch(cx: &mut TestAppContext) {
    let (window, view) = filled(cx);
    let step = |label: &str, state| jnana_db::SshStep { label: label.into(), state };
    act(cx, window, |_, cx| {
        view.update(cx, |d, cx| {
            d.ssh_on = true;
            d.show_page(super::logic::Page::Ssh, cx);
            let profile = d.preview_profile(cx);
            d.tunnel.begin(profile);
            d.tunnel_progressed(
                vec![
                    step("SSH dana@bastion.example.com:22", jnana_db::SshStepState::Passed { detail: String::new(), ms: 240 }),
                    step(
                        "Tunnel to db.example.com:5432",
                        jnana_db::SshStepState::Failed { detail: "Nothing listening".into(), help: String::new(), said: None, ms: 18 },
                    ),
                ],
                cx,
            );
            d.tunnel.ended(false);
            cx.notify();
        })
    });
    assert_eq!(line(cx, window, "tunnel-title").as_deref(), Some("The tunnel doesn’t work"));
    look(cx, window, |window, _| {
        // Named for a screen reader, not by their placeholders.
        assert_eq!(window.find("ssh-host").label(), Some("SSH host"));
        assert_eq!(window.find("ssh-port").label(), Some("SSH port"));
        assert!(window.find("tunnel-answer").bounds().top() >= window.find("test-tunnel").bounds().bottom(), "under the switch and its button");
    });
    act(cx, window, |window, cx| window.click("hide-tunnel", cx));
    look(cx, window, |window, _| assert!(window.try_find("tunnel-answer").is_none()));
    // What had the focus is gone; Esc still closes the form.
    act(cx, window, |window, cx| window.press("escape", cx));
    assert!(!look(cx, window, |window, cx| window.has_active_dialog(cx)), "Esc closes it");
}

fn copied(cx: &mut TestAppContext, window: AnyWindowHandle) -> String {
    act(cx, window, |window, cx| window.click("copy-details", cx));
    cx.update(|cx| cx.read_from_clipboard().and_then(|c| c.text())).expect("copied")
}

/// Takes the failed step's fix; what it starts is stopped at once, so no
/// test waits on a server.
fn take_fix(cx: &mut TestAppContext, window: AnyWindowHandle, view: &Entity<ConnectionDialog>) {
    act(cx, window, |window, cx| {
        view.update(cx, |d, cx| {
            let fix = d.attempt.error().and_then(|copy| copy.fix.as_ref()).expect("a fix").0;
            d.apply_fix(fix, window, cx);
            assert!(matches!(d.attempt, Attempt::Running { test_only: true, .. }), "a test is tried again as a test");
            d.cancel_connect(cx);
        })
    });
}

#[gpui_kit::test]
fn a_test_under_way_shows_its_steps_where_name_and_group_stand(cx: &mut TestAppContext) {
    let (window, view) = filled(cx);
    let host = look(cx, window, |window, _| window.find("host").bounds());
    under_way(cx, window, &view, vec![done(12, ""), done(9, "Verified"), StageState::Running]);
    look(cx, window, |window, _| {
        assert_eq!(window.find("host").bounds(), host, "what is being tried stays where it was");
        assert!(window.try_find("name").is_none() && window.try_find("group").is_none() && window.try_find("result-band").is_none());
        assert!(window.try_find("password").is_some() && window.try_find("stop").is_some());
        assert_eq!(window.find("connection-log").label(), Some("Testing: Sign in as app"));
    });
    assert_eq!(line(cx, window, "steps-0").as_deref(), Some("Reach db.example.com:5432, done, 12.0 ms"));
    assert_eq!(line(cx, window, "steps-1").as_deref(), Some("TLS, done, Encrypted, certificate checked, 9.00 ms"));
    assert_eq!(line(cx, window, "steps-3").as_deref(), Some("Open shop, waiting"));
    // A step that takes long says when Jnana gives up on it.
    act(cx, window, |_, cx| {
        view.update(cx, |d, cx| {
            let Attempt::Running { rows, .. } = &mut d.attempt else { panic!("under way") };
            rows[2].state = Some(RowState::Running(Instant::now() - Duration::from_secs(6), None));
            cx.notify();
        })
    });
    assert_eq!(
        line(cx, window, "steps-2").as_deref(),
        Some("Sign in as app, under way, nothing back yet, Jnana stops waiting at 30 s, 6 s")
    );
    act(cx, window, |window, cx| window.click("stop", cx));
    assert!(view.read_with(cx, |d, _| matches!(d.attempt, Attempt::Idle)));
    look(cx, window, |window, _| assert!(window.try_find("name").is_some() && window.try_find("connection-log").is_none()));
}

#[gpui_kit::test]
fn a_connected_test_keeps_its_steps_until_hidden_or_edited(cx: &mut TestAppContext) {
    let (window, view) = filled(cx);
    let profile = under_way(cx, window, &view, vec![done(12, ""), StageState::Off, done(14, ""), done(7, "PostgreSQL 17.2")]);
    act(cx, window, |_, cx| {
        view.update(cx, |d, cx| {
            let Attempt::Running { rows, .. } = &d.attempt else { panic!("under way") };
            let rows = rows.clone();
            d.attempt = Attempt::Tested { rows, server: "PostgreSQL 17.2".into(), took: Duration::from_millis(42), profile: profile.clone() };
            cx.notify();
        })
    });
    assert_eq!(line(cx, window, "connection-log").as_deref(), Some("Connected to PostgreSQL 17.2 in 42.0 ms"));
    look(cx, window, |window, _| assert!(window.try_find("log-unsaved").is_some(), "a good test saves nothing, and says so"));
    assert_eq!(line(cx, window, "steps-1").as_deref(), Some("TLS, left out, Off, so not encrypted"));
    let text = copied(cx, window);
    for said in ["Connected: PostgreSQL 17.2, 42.0 ms in all", "TLS: off, so not encrypted", "Sign in as app: done, 14.0 ms", "Open shop: done, 7.00 ms, PostgreSQL 17.2"] {
        assert!(text.contains(said), "{said} in {text}");
    }
    act(cx, window, |window, cx| window.click("hide-steps", cx));
    look(cx, window, |window, _| {
        assert!(window.try_find("name").is_some() && window.try_find("connection-log").is_none());
        assert_eq!(window.find("result-band").label(), Some("Connected to PostgreSQL 17.2 in 42.0 ms"));
    });
    act(cx, window, |window, cx| window.click("show-steps", cx));
    assert!(line(cx, window, "steps-0").is_some(), "the same steps again");
    typed(cx, window, &view, |d| &d.inputs.host, "db2.example.com");
    look(cx, window, |window, _| assert!(window.try_find("connection-log").is_none() && window.try_find("name").is_some()));
}

#[gpui_kit::test]
fn a_server_that_does_not_answer_is_tried_again_and_copies_every_step(cx: &mut TestAppContext) {
    let (window, view) = filled(cx);
    failed_at(cx, window, &view, vec![StageState::Failed { elapsed: Duration::from_secs(5), detail: "No answer".into() }], 0, ConnectErrorKind::Unreachable, "No answer within 5 s.");
    assert_eq!(line(cx, window, "steps-0").as_deref(), Some("Reach db.example.com:5432, failed, No answer, 5.00 s"));
    assert!(line(cx, window, "steps-not-tried").is_some_and(|l| l == "Not tried: TLS, Sign in as app, Open shop"));
    look(cx, window, |window, _| {
        assert!(window.try_find("steps-0-fix").is_some(), "Try again");
        assert!(window.try_find("steps-0-said").is_none(), "Jnana's own words are not quoted as a server's");
        assert!(window.find("host").label().is_some_and(|l| l.contains("wrong")), "the field says it, not by colour alone");
        assert!(window.try_find("page-connection-dot").is_some());
        assert!(window.try_find("save-without-connecting").is_some());
    });
    let text = copied(cx, window);
    for said in ["Stages:", "Failed after 52.0 ms", "Reach db.example.com:5432: failed: No answer, 5.00 s", "Open shop: not tried"] {
        assert!(text.contains(said), "{said} in {text}");
    }
    take_fix(cx, window, &view);
}

#[gpui_kit::test]
fn a_server_that_wants_tls_marks_the_tls_page_and_offers_it(cx: &mut TestAppContext) {
    let (window, view) = filled(cx);
    failed_at(cx, window, &view, vec![done(12, "")], 1, ConnectErrorKind::TlsRequired, "FATAL: no pg_hba.conf entry, no encryption");
    assert_eq!(line(cx, window, "steps-1").as_deref(), Some("TLS, failed, Encryption required"));
    look(cx, window, |window, _| {
        assert!(window.try_find("steps-1-fix").is_some() && window.try_find("steps-1-said").is_some());
        assert!(window.try_find("page-tls-dot").is_some() && window.try_find("page-connection-dot").is_none());
    });
}

#[gpui_kit::test]
fn a_refused_password_marks_its_field_offers_no_button_and_is_never_copied(cx: &mut TestAppContext) {
    let (window, view) = filled(cx);
    type_in(cx, window, &view, |d| &d.inputs.password, "hunter22");
    let message = "FATAL: password hunter22 rejected for app";
    failed_at(cx, window, &view, vec![done(12, ""), done(9, "Encrypted")], 2, ConnectErrorKind::AuthFailed, message);
    assert_eq!(line(cx, window, "steps-2").as_deref(), Some("Sign in as app, failed, Password refused"));
    look(cx, window, |window, _| {
        assert!(window.try_find("steps-2-fix").is_none());
        assert!(window.find("password").label().is_some_and(|l| l.contains("wrong")));
        assert!(window.find("connection-log").label().is_some_and(|l| !l.contains("hunter22")));
    });
    view.read_with(cx, |d, _| {
        let said = d.attempt.error().and_then(|c| c.said.clone()).expect("the server's words").1;
        assert!(!said.contains("hunter22") && said.contains("••••"), "{said}");
    });
    let text = copied(cx, window);
    assert!(!text.contains("hunter22"), "{text}");
}

#[gpui_kit::test]
fn a_missing_database_can_be_left_empty(cx: &mut TestAppContext) {
    let (window, view) = filled(cx);
    let signed_in = StageState::Done { elapsed: Duration::ZERO, detail: String::new() };
    failed_at(cx, window, &view, vec![done(12, ""), StageState::Off, signed_in], 3, ConnectErrorKind::UnknownDatabase, "FATAL: database \"shop\" does not exist");
    assert_eq!(line(cx, window, "steps-2").as_deref(), Some("Sign in as app, done"), "its time is said once, at Open");
    assert_eq!(line(cx, window, "steps-3").as_deref(), Some("Open shop, failed, Not found"));
    look(cx, window, |window, _| assert!(window.try_find("steps-3-fix").is_some()));
    take_fix(cx, window, &view);
    assert_eq!(value(cx, &view, |d| &d.inputs.database), "");
}

/// Through two SSH hosts: every step is listed before anything answers, a
/// refused key says which host, and all seven fit the smallest window.
#[gpui_kit::test]
fn the_ssh_steps_are_listed_from_the_start_and_fit_the_smallest_window(cx: &mut TestAppContext) {
    let window = setup_sized(cx, 880., 560.);
    let mut p = ConnectionProfile::new(Engine::Postgres);
    p.name = "Behind two".into();
    p.host = "db.internal".into();
    p.user = "app".into();
    p.database = "shop".into();
    let mut ssh = SshTunnel::new("bastion.example.com", "app");
    ssh.jumps.push(jnana_db::SshHop { host: "jump.example.com".into(), port: 22, port_given: None, user: "app".into(), auth: jnana_db::SshAuth::Agent, secret: String::new() });
    p.ssh = Some(ssh);
    store(cx, &p);
    let view = open_in(cx, window, Mode::Edit(p.id, None));
    under_way(cx, window, &view, vec![done(18, ""), StageState::Running]);
    let listed = [
        "Reach jump.example.com:22",
        "SSH app@jump.example.com:22",
        "SSH app@bastion.example.com:22",
        "Tunnel to db.internal:5432",
        "TLS",
        "Sign in as app",
        "Open shop",
    ];
    for (id, step) in ["steps-0", "steps-1", "steps-2", "steps-3", "steps-4", "steps-5", "steps-6"].into_iter().zip(listed) {
        assert!(line(cx, window, id).is_some_and(|l| l.starts_with(step)), "{step}");
    }
    look(cx, window, |window, _| {
        let (last, footer) = (window.find("steps-6").bounds(), window.find("footer-status").bounds());
        assert!(last.bottom() <= footer.top(), "{last:?} is above the footer {footer:?}");
    });
    failed_at(cx, window, &view, vec![done(18, ""), done(240, "")], 2, ConnectErrorKind::TunnelFailed { hop: 1 }, "bastion.example.com refused the key for app.");
    assert_eq!(line(cx, window, "steps-2").as_deref(), Some("SSH app@bastion.example.com:22, failed, Key refused"));
    look(cx, window, |window, _| assert!(window.try_find("page-ssh-dot").is_some()));
    act(cx, window, |window, cx| window.click("steps-2-fix", cx));
    view.read_with(cx, |d, _| {
        assert_eq!(d.page, Page::Ssh);
        assert!(matches!(d.attempt, Attempt::Failed { .. }), "opening the page changes nothing");
    });
}

#[gpui_kit::test]
fn unreachable_keeps_the_details_and_can_be_saved(cx: &mut TestAppContext) {
    let (window, view) = open(cx, Mode::New);
    type_in(cx, window, &view, |d| &d.inputs.host, "db.example.com");
    unreachable(cx, window, &view);
    let profile = collected(cx, &view);
    look(cx, window, |window, _| {
        assert!(window.try_find("connection-log").is_some() && window.try_find("save-without-connecting").is_some());
        assert_eq!(window.find("host").value(), Some("db.example.com"), "details are kept");
    });
    act(cx, window, |window, cx| window.click("save-without-connecting", cx));
    let (name, status) = cx.update(|cx| {
        let c = ConnectionRegistry::global(cx).read(cx);
        let p = c.profile(profile.id).cloned().expect("saved");
        (p.name, c.status(profile.id))
    });
    assert_eq!(name, "db.example.com", "the suggested name: no database, so the host");
    assert_eq!(status, crate::ConnStatus::Idle, "not connected");
    assert!(!look(cx, window, |window, cx| window.has_active_dialog(cx)));
}

// 4. The environment.

#[gpui_kit::test]
fn the_environment_offers_local_and_follows_the_host_until_chosen(cx: &mut TestAppContext) {
    let (window, view) = open(cx, Mode::New);
    typed(cx, window, &view, |d| &d.inputs.host, "localhost");
    assert_eq!(view.read_with(cx, |d, _| d.profile.environment), Some(Environment::Local));
    typed(cx, window, &view, |d| &d.inputs.host, "db.prod.internal");
    typed(cx, window, &view, |d| &d.inputs.database, "shop");
    view.read_with(cx, |d, cx| {
        assert_eq!(d.profile.environment, Some(Environment::Production));
        assert!(d.profile.confirms_commits(), "Production always confirms");
        assert_eq!(d.profile.reconnect, ReconnectMode::Manual, "Production starts on Manual (D9)");
        assert_eq!(d.name_placeholder(cx), "shop on db.prod.internal");
    });
    look(cx, window, |window, _| assert!(window.try_find("production-line").is_some()));
    // Once chosen (the second segment is Local), a new host doesn't move it.
    act(cx, window, |window, cx| window.within("environment").click(1usize, cx));
    typed(cx, window, &view, |d| &d.inputs.host, "db.prod.internal");
    assert_eq!(view.read_with(cx, |d, _| d.profile.environment), Some(Environment::Local));
}

// 5. Focus and keys.

#[gpui_kit::test]
fn focus_starts_on_host_and_tab_goes_as_the_eye_reads(cx: &mut TestAppContext) {
    let (window, _) = open(cx, Mode::New);
    let focused = |cx: &mut TestAppContext, id: &'static str| look(cx, window, |window, _| window.find(id).focused());
    assert_eq!(focused(cx, "host"), Some(true));
    for id in ["port", "database", "user", "password"] {
        act(cx, window, |window, cx| window.press("tab", cx));
        assert_eq!(focused(cx, id), Some(true), "{id} is next");
    }
}

#[gpui_kit::test]
fn edit_focuses_host_and_enter_password_focuses_the_password(cx: &mut TestAppContext) {
    let window = setup(cx);
    let profile = saved(cx, "nfs-prod");
    open_in(cx, window, Mode::Edit(profile.id, None));
    assert_eq!(look(cx, window, |window, _| window.find("host").focused()), Some(true));
    act(cx, window, |window, cx| window.press("escape", cx));
    open_in(cx, window, Mode::Edit(profile.id, Some(Section::Password)));
    assert_eq!(look(cx, window, |window, _| window.find("password").focused()), Some(true));
}

// 6. The smallest window.

#[gpui_kit::test]
fn the_page_needs_no_scrolling_in_the_smallest_window(cx: &mut TestAppContext) {
    let window = setup_sized(cx, 880., 560.);
    let view = open_in(cx, window, Mode::New);
    for engine in [Engine::Postgres, Engine::MySql, Engine::Oracle] {
        act(cx, window, |window, cx| view.update(cx, |d, cx| d.set_engine(engine, window, cx)));
        look(cx, window, |window, _| {
            let band = window.find("result-band").bounds();
            let last = window.find("tab-colour").bounds();
            assert!(last.bottom() <= band.top() + px(0.5), "{engine:?}: {last:?} ends above the band {band:?}");
            let footer = window.find("footer-status").bounds();
            assert!(band.bottom() <= footer.top() && window.find("connect").bounds().bottom() <= px(560.), "{engine:?}");
        });
    }
}

// 7. Names and targets.

#[gpui_kit::test]
fn fields_are_named_and_targets_are_large_enough(cx: &mut TestAppContext) {
    let (window, _) = open(cx, Mode::New);
    look(cx, window, |window, _| {
        for (id, name) in [("host", "Host"), ("port", "Port"), ("database", "Database"), ("user", "User"), ("password", "Password"), ("name", "Name"), ("group", "Group")] {
            assert_eq!(window.find(id).label(), Some(name), "{id}");
        }
        for id in ["keep-password", "tab-colour", "address-copy", "test-only", "connect"] {
            assert!(window.find(id).bounds().size.height >= px(23.5), "{id}: {:?}", window.find(id).bounds());
        }
    });
}

// What is typed stays.

#[gpui_kit::test]
fn switching_the_engine_and_back_loses_nothing_typed(cx: &mut TestAppContext) {
    let (window, view) = open(cx, Mode::New);
    let fields: [(Field, &str); 6] = [
        (|d| &d.inputs.host, "db.example.com"),
        (|d| &d.inputs.port, "5433"),
        (|d| &d.inputs.database, "shop"),
        (|d| &d.inputs.user, "app"),
        (|d| &d.inputs.password, "typed"),
        (|d| &d.inputs.opens_in, "sales"),
    ];
    for (field, text) in fields {
        type_in(cx, window, &view, field, text);
    }
    let before = collected(cx, &view);
    for engine in [Engine::Oracle, Engine::MySql, Engine::Postgres] {
        act(cx, window, |window, cx| view.update(cx, |d, cx| d.set_engine(engine, window, cx)));
    }
    assert_eq!(collected(cx, &view), before);
}

#[gpui_kit::test]
fn mysql_has_an_optional_database_and_no_oracle_choices(cx: &mut TestAppContext) {
    let (window, view) = open(cx, Mode::New);
    act(cx, window, |window, cx| view.update(cx, |d, cx| d.set_engine(Engine::MySql, window, cx)));
    look(cx, window, |window, _| {
        for id in ["host", "database", "user", "password"] {
            assert!(window.try_find(id).is_some(), "{id} is shown");
        }
        assert!(window.try_find("tns-alias").is_none() && window.try_find("sysdba").is_none());
        assert!(window.try_find("Service name-menu").is_none());
    });
    type_in(cx, window, &view, |d| &d.inputs.host, "10.0.4.12:3307");
    let p = collected(cx, &view);
    assert_eq!((p.engine, p.host.as_str(), p.port), (Engine::MySql, "10.0.4.12", 3307));
    assert_eq!(p.database, "", "a database is optional");
    assert_eq!(p.user, "root", "an empty user is MySQL's default");
    type_in(cx, window, &view, |d| &d.inputs.host, "10.0.4.12");
    type_in(cx, window, &view, |d| &d.inputs.database, "crm");
    let p = collected(cx, &view);
    assert_eq!((p.port, p.database.as_str()), (3306, "crm"), "the default port");
}

#[gpui_kit::test]
fn a_new_oracle_connection_starts_on_tns_alias_when_there_are_aliases(cx: &mut TestAppContext) {
    use jnana_db::OracleConnectBy;
    let (window, view) = open(cx, Mode::New);
    let alias = crate::core_api::TnsAlias {
        name: "SHOP_PROD".into(),
        host: "ora.prod.internal".into(),
        port: 1522,
        service: Some("SHOPPDB".into()),
        sid: None,
        tls: false,
        descriptor: "(DESCRIPTION=…)".into(),
        file: PathBuf::from("tnsnames.ora"),
    };
    act(cx, window, |window, cx| {
        view.update(cx, |d, cx| {
            d.tns_aliases = vec![alias.clone()];
            d.set_engine(Engine::Oracle, window, cx)
        })
    });
    let p = collected(cx, &view);
    assert_eq!(p.engine_settings.oracle.connect_by, OracleConnectBy::Tns("SHOP_PROD".into()));
    look(cx, window, |window, _| assert!(window.try_find("tns-alias").is_some()));
}

/// Module sweep: Oracle connects by service name, SID or a TNS alias; each
/// gives its own connect string, and an alias replaces host and service.
#[gpui_kit::test]
fn oracle_connects_by_service_sid_or_tns_alias(cx: &mut TestAppContext) {
    use jnana_db::{OracleConnectAs, OracleConnectBy};
    let (window, view) = open(cx, Mode::New);
    act(cx, window, |window, cx| view.update(cx, |d, cx| d.set_engine(Engine::Oracle, window, cx)));
    look(cx, window, |window, _| {
        assert!(window.try_find("Service name-menu").is_some(), "the label chooses");
        assert!(window.try_find("sysdba").is_some());
        assert!(window.try_find("host").is_some() && window.try_find("database").is_some());
        assert!(window.try_find("tns-alias").is_none(), "Service name by default");
    });
    type_in(cx, window, &view, |d| &d.inputs.host, "db.internal");
    type_in(cx, window, &view, |d| &d.inputs.database, "FREEPDB1");
    let p = collected(cx, &view);
    assert_eq!(p.engine_settings.oracle.connect_by, OracleConnectBy::Service);
    assert_eq!(p.ezconnect(), "db.internal:1521/FREEPDB1");
    assert_eq!(p.user, "system", "an empty user is Oracle's default");

    // SID: the same field, the older form of the string.
    act(cx, window, |_, cx| view.update(cx, |d, cx| d.set_oracle_by(1, cx)));
    look(cx, window, |window, _| assert!(window.try_find("SID-menu").is_some() && window.try_find("tns-alias").is_none()));
    let p = collected(cx, &view);
    assert_eq!(p.engine_settings.oracle.connect_by, OracleConnectBy::Sid);
    assert_eq!(p.ezconnect(), "db.internal:1521:FREEPDB1");

    // TNS alias: host and port are the alias's, read only.
    let alias = crate::core_api::TnsAlias {
        name: "SHOP_PROD".into(),
        host: "ora.prod.internal".into(),
        port: 1522,
        service: Some("SHOPPDB".into()),
        sid: None,
        tls: false,
        descriptor: "(DESCRIPTION=…)".into(),
        file: PathBuf::from("tnsnames.ora"),
    };
    act(cx, window, |_, cx| {
        view.update(cx, |d, cx| {
            d.tns_aliases = vec![alias.clone()];
            d.set_oracle_by(2, cx)
        })
    });
    look(cx, window, |window, _| {
        assert!(window.try_find("tns-alias").is_some(), "the alias picker");
        assert!(window.try_find("host").is_none() && window.try_find("database").is_none());
    });
    assert_eq!(value(cx, &view, |d| &d.inputs.alias_host), "ora.prod.internal");
    let p = collected(cx, &view);
    assert_eq!(p.engine_settings.oracle.connect_by, OracleConnectBy::Tns("SHOP_PROD".into()));
    assert_eq!((p.host.as_str(), p.port, p.database.as_str()), ("ora.prod.internal", 1522, "SHOPPDB"));
    assert_eq!(p.ezconnect(), "SHOP_PROD");

    // Connect as SYSDBA, and back.
    act(cx, window, |window, cx| window.click("sysdba", cx));
    assert_eq!(collected(cx, &view).engine_settings.oracle.connect_as, OracleConnectAs::Sysdba);
    act(cx, window, |window, cx| window.click("sysdba", cx));
    assert_eq!(collected(cx, &view).engine_settings.oracle.connect_as, OracleConnectAs::Normal);
}

// Edit and Duplicate.

#[gpui_kit::test]
fn edit_never_puts_the_saved_password_in_its_field(cx: &mut TestAppContext) {
    let window = setup(cx);
    let profile = saved(cx, "nfs-prod");
    let view = open_in(cx, window, Mode::Edit(profile.id, None));
    assert_eq!(value(cx, &view, |d| &d.inputs.password), "");
    assert_eq!(collected(cx, &view).password, "secretpw", "untouched, the saved one is kept");
    look(cx, window, |window, _| assert!(window.try_find("toggle-mask").is_none(), "nothing to show"));
    typed(cx, window, &view, |d| &d.inputs.password, "another");
    look(cx, window, |window, _| assert!(window.try_find("toggle-mask").is_some(), "one typed now can be shown"));
    assert_eq!(collected(cx, &view).password, "another");
}

#[gpui_kit::test]
fn an_open_connection_whose_tunnel_is_silent_is_not_called_open(cx: &mut TestAppContext) {
    let window = setup(cx);
    let profile = saved(cx, "nfs-prod");
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.simulate_session(profile.id, cx)));
    open_in(cx, window, Mode::Edit(profile.id, None));
    assert_eq!(line(cx, window, "open-chip").as_deref(), Some("Open"));
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.set_tunnel_silent_for_test(profile.id, true, cx)));
    assert_eq!(line(cx, window, "open-chip").as_deref(), Some("Not answering"));
}

#[gpui_kit::test]
fn edit_opens_on_the_ssh_page_and_marks_changes(cx: &mut TestAppContext) {
    let window = setup(cx);
    let profile = saved(cx, "nfs-prod");
    let view = open_in(cx, window, Mode::Edit(profile.id, Some(Section::Ssh)));
    view.read_with(cx, |d, _| {
        assert!(matches!(d.kind, Kind::Edit { .. }));
        assert_eq!(d.page, super::logic::Page::Ssh);
    });
    look(cx, window, |window, _| {
        assert_eq!(window.find("ssh-host").focused(), Some(true));
        assert!(window.try_find("save").is_some() && window.try_find("more").is_some());
        assert!(window.try_find("open-chip").is_some(), "Open or Not open beside the title");
    });
    act(cx, window, |window, cx| {
        let input = view.read(cx).inputs.ssh_host.clone();
        input.update(cx, |s, cx| s.set_value("bastion-2.nfs.internal", window, cx));
    });
    let changes = view.read_with(cx, |d, cx| {
        let Kind::Edit { original, .. } = &d.kind else { unreachable!() };
        super::logic::changes(original, &d.preview_profile(cx))
    });
    assert_eq!(changes.len(), 1);
    assert_eq!((changes[0].old.as_str(), changes[0].new.as_str()), ("bastion.nfs.internal", "bastion-2.nfs.internal"));
    // Save writes it.
    act(cx, window, |window, cx| window.click("save", cx));
    let host = cx.update(|cx| ConnectionRegistry::global(cx).read(cx).profile(profile.id).and_then(|p| p.ssh.clone()).map(|s| s.host));
    assert_eq!(host.as_deref(), Some("bastion-2.nfs.internal"));
}

#[gpui_kit::test]
fn a_changed_host_says_what_it_was(cx: &mut TestAppContext) {
    let window = setup(cx);
    let profile = saved(cx, "nfs-prod");
    let view = open_in(cx, window, Mode::Edit(profile.id, None));
    typed(cx, window, &view, |d| &d.inputs.host, "db-2.internal");
    look(cx, window, |window, _| {
        assert!(window.try_find("Host-was").is_some());
        assert!(window.try_find("page-connection-dot").is_some());
    });
}

/// What page 1 gave up is on the engine's session page.
#[gpui_kit::test]
fn opens_in_and_ezconnect_are_on_the_session_page(cx: &mut TestAppContext) {
    let window = setup(cx);
    let mut p = ConnectionProfile::new(Engine::Oracle);
    p.name = "Ledger".into();
    p.host = "db.internal".into();
    p.database = "FREEPDB1".into();
    p.user = "app".into();
    store(cx, &p);
    open_in(cx, window, Mode::Edit(p.id, Some(Section::Engine)));
    look(cx, window, |window, _| {
        assert!(window.try_find("opens-in").is_some());
        assert!(window.try_find("ezconnect").is_some());
    });
}

#[gpui_kit::test]
fn duplicate_copies_everything_but_the_password(cx: &mut TestAppContext) {
    let window = setup(cx);
    let profile = saved(cx, "nfs-prod");
    let view = open_in(cx, window, Mode::Duplicate(profile.id));
    view.read_with(cx, |d, _| {
        assert!(matches!(d.kind, Kind::Duplicate { .. }));
        assert_ne!(d.profile.id, profile.id);
        assert_eq!(d.profile.tls_mode, TlsMode::VerifyFull);
        assert!(d.ssh_on);
    });
    assert_eq!(value(cx, &view, |d| &d.inputs.name), "nfs-prod copy");
    assert_eq!(value(cx, &view, |d| &d.inputs.password), "");
    assert_eq!(collected(cx, &view).password, "");
    look(cx, window, |window, _| assert_eq!(window.find("host").focused(), Some(true)));
}

#[gpui_kit::test]
fn escape_closes_the_dialog(cx: &mut TestAppContext) {
    let (window, _) = open(cx, Mode::New);
    assert!(look(cx, window, |window, cx| window.has_active_dialog(cx)));
    act(cx, window, |window, cx| window.press("escape", cx));
    assert!(!look(cx, window, |window, cx| window.has_active_dialog(cx)));
}

#[gpui_kit::test]
fn a_successful_connect_saves_under_the_suggested_name(cx: &mut TestAppContext) {
    // The saved connection opens its session on the database runtime's threads.
    cx.executor().allow_parking();
    let (window, view) = open(cx, Mode::New);
    type_in(cx, window, &view, |d| &d.inputs.host, "db.internal");
    type_in(cx, window, &view, |d| &d.inputs.database, "shop");
    let mut profile = collected(cx, &view);
    profile.name.clear();
    act(cx, window, |_, cx| view.update(cx, |d, cx| d.saved_after_connect(profile.clone(), cx)));
    let name = cx.update(|cx| ProfileStore::global(cx).read(cx).profile(profile.id).map(|p| p.name.clone()));
    assert_eq!(name.as_deref(), Some("shop on db.internal"), "saved before the first tab opens; no Save step");
}

fn saved_read_only(cx: &mut TestAppContext, name: &str, engine: Engine) -> ConnectionProfile {
    let mut p = ConnectionProfile::new(engine);
    p.name = name.into();
    p.host = "db.internal".into();
    p.user = "NFS_OPS".into();
    p.read_only = true;
    store(cx, &p);
    p
}

/// Scrolls the dialog's body down over `over`, as a user would to read
/// what follows an opened section near the bottom.
fn scroll_down(cx: &mut TestAppContext, window: AnyWindowHandle, over: &'static str) {
    // Far enough for the longest page (Safety grew an Agents field in 11f);
    // the scroll stops at the end.
    let delta = gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-2400.)));
    act(cx, window, |window, cx| window.scroll(over, delta, cx));
}

#[gpui_kit::test]
#[ignore = "manual test for now: the headless click on Copy, inside the scrolled dialog, does not reach the button"]
fn oracle_read_only_shows_the_read_only_user_advice(cx: &mut TestAppContext) {
    let window = setup(cx);
    let profile = saved_read_only(cx, "nfs-ora", Engine::Oracle);
    open_in(cx, window, Mode::Edit(profile.id, Some(Section::Safety)));
    scroll_down(cx, window, "read-only");
    look(cx, window, |window, _| {
        assert!(window.try_find("oracle-read-only-advice").is_some(), "Oracle can't enforce read-only: advice shown");
        // The user name is part of the sentence, so it wraps with it.
        let guard = window.find("oracle-advice-guard");
        assert!(guard.label().is_some_and(|l| l.ends_with("This connection signs in as NFS_OPS.")), "{:?}", guard.label());
        assert!(window.try_find("read-only-enforced").is_none());
    });
    // Copy puts the example grant on the clipboard. Scrolled to the end, the
    // advice sits above the fold: step back up over the page until Copy shows.
    for _ in 0..30 {
        let over = look(cx, window, |window, _| {
            let shown = |id: &'static str| window.find_all(id).iter().any(|e| e.visible());
            if shown("oracle-advice-copy") {
                return None;
            }
            // Scroll over a control on the page that is in view.
            ["statement-timeout", "row-limit"].into_iter().find(|id| shown(id))
        });
        let Some(over) = over else { break };
        let step = gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(60.)));
        act(cx, window, |window, cx| window.scroll(over, step, cx));
    }
    // Then clear of the dialog's header, which sits over the top of the page
    // and would take the click.
    for _ in 0..10 {
        if look(cx, window, |window, _| window.find("oracle-advice-copy").bounds().top() > px(320.)) {
            break;
        }
        let step = gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(60.)));
        act(cx, window, |window, cx| window.scroll("oracle-advice-copy", step, cx));
    }
    let at = look(cx, window, |window, _| window.find("oracle-advice-copy").bounds());
    act(cx, window, |window, cx| window.click("oracle-advice-copy", cx));
    let copied = cx.update(|cx| cx.read_from_clipboard().and_then(|c| c.text()));
    let copied = copied.unwrap_or_else(|| panic!("the grant was copied (Copy at {at:?})"));
    assert!(copied.starts_with("CREATE USER nfs_ops_ro"), "{copied}");
    assert!(copied.contains("GRANT SELECT ON nfs_ops.table_name TO nfs_ops_ro;"));
}

#[gpui_kit::test]
fn postgres_read_only_says_the_server_enforces_it(cx: &mut TestAppContext) {
    let window = setup(cx);
    let profile = saved_read_only(cx, "nfs-pg", Engine::Postgres);
    open_in(cx, window, Mode::Edit(profile.id, Some(Section::Safety)));
    look(cx, window, |window, _| {
        assert!(window.try_find("read-only-enforced").is_some());
        assert!(window.try_find("oracle-read-only-advice").is_none(), "no advice where the server enforces it");
        // A segmented control registers its tabs, not itself.
        assert_eq!(window.within("reconnect-mode").find_all(gpui_kit::ElementId::Integer(0)).len(), 1, "the reconnect choice is shown");
    });
}

#[gpui_kit::test]
fn production_defaults_to_manual_reconnect_until_the_user_chooses(cx: &mut TestAppContext) {
    let (window, view) = open(cx, Mode::New);
    act(cx, window, |_, cx| view.update(cx, |d, cx| d.set_environment(Some(Environment::Production), cx)));
    view.read_with(cx, |d, _| assert_eq!(d.profile.reconnect, ReconnectMode::Manual));
    act(cx, window, |_, cx| view.update(cx, |d, cx| d.set_environment(Some(Environment::Development), cx)));
    view.read_with(cx, |d, _| assert_eq!(d.profile.reconnect, ReconnectMode::Automatic));
    // A choice the user made outlives a change of environment.
    act(cx, window, |_, cx| view.update(cx, |d, _| d.set_reconnect(ReconnectMode::Automatic)));
    act(cx, window, |_, cx| view.update(cx, |d, cx| d.set_environment(Some(Environment::Production), cx)));
    view.read_with(cx, |d, _| assert_eq!(d.profile.reconnect, ReconnectMode::Automatic));
}

/// Edit connection › Connections (phase 5a; its own page since phase 11):
/// the limit's hint is in view without scrolling, above the footer, and
/// the footer says a new limit applies at once.
#[gpui_kit::test]
fn the_connections_page_shows_its_hint_and_applies_at_once(cx: &mut TestAppContext) {
    let window = setup(cx);
    let mut p = ConnectionProfile::new(Engine::Postgres);
    p.name = "nfs-prod".into();
    p.host = "db.internal".into();
    p.max_sessions = 4;
    store(cx, &p);
    let view = open_in(cx, window, Mode::Edit(p.id, Some(Section::Connections)));
    act(cx, window, |_, cx| view.update(cx, |d, _| d.profile.max_sessions = 6));
    look(cx, window, |window, _| {
        assert!(window.try_find("sessions-hint").is_none(), "Safety no longer sets the sessions");
        let hint = window.find("Query connections-hint-0");
        let footer = window.find("footer-status");
        assert!(hint.visible(), "the hint is in view");
        assert!(hint.bounds().bottom() <= footer.bounds().top(), "{:?} ends above {:?}", hint.bounds(), footer.bounds());
    });
}

/// 16 Dec (the user): agents' access is the same on every connection, so
/// the dialog has no Agents field, on Production too.
#[gpui_kit::test]
fn the_dialog_has_no_agent_access_field(cx: &mut TestAppContext) {
    let window = setup(cx);
    let mut p = ConnectionProfile::new(Engine::Postgres);
    p.name = "Local Postgres".into();
    p.host = "localhost".into();
    p.database = "shop".into();
    p.user = "postgres".into();
    p.environment = Some(jnana_db::Environment::Production);
    store(cx, &p);
    open_in(cx, window, Mode::Edit(p.id, None));
    look(cx, window, |window, _| assert!(window.try_find("agent-access").is_none(), "no Agents field"));
}

/// Board AC: Confirm commits is the Autocommit tick, not a dialog setting:
/// the user unticks Autocommit in a terminal while Edit is open, and Save
/// keeps that tick as stored.
#[gpui_kit::test]
fn saving_an_edit_keeps_the_stored_autocommit_tick(cx: &mut TestAppContext) {
    let window = setup(cx);
    let mut p = ConnectionProfile::new(Engine::Postgres);
    p.name = "Staging Postgres".into();
    p.host = "db.internal".into();
    p.database = "shop".into();
    p.confirm_commits = false;
    store(cx, &p);
    let view = open_in(cx, window, Mode::Edit(p.id, Some(Section::Safety)));
    // The terminal's Autocommit tick, unticked meanwhile.
    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.set_confirm_commits(p.id, true, cx)));
    act(cx, window, |window, cx| view.update(cx, |d, cx| d.save_edit(window, cx)));
    let stored = cx.update(|cx| ProfileStore::global(cx).read(cx).profile(p.id).map(|p| p.confirm_commits));
    assert_eq!(stored, Some(true), "Save didn't write the dialog's stale copy over the tick");
}

/// Run 7: Autocommit unticked (Confirm commits) and nothing touched in
/// between: Save keeps it unticked; the user ticking Autocommit while Edit
/// is open makes Save keep that instead.
#[gpui_kit::test]
fn saving_an_edit_leaves_confirm_commits_as_the_tick_says(cx: &mut TestAppContext) {
    let window = setup(cx);
    let mut p = ConnectionProfile::new(Engine::Postgres);
    p.name = "Shop".into();
    p.host = "127.0.0.1".into();
    p.database = "shop".into();
    p.confirm_commits = true;
    store(cx, &p);
    let stored = |cx: &mut TestAppContext| cx.update(|cx| ProfileStore::global(cx).read(cx).profile(p.id).map(|p| p.confirm_commits));
    let view = open_in(cx, window, Mode::Edit(p.id, Some(Section::Safety)));
    act(cx, window, |window, cx| view.update(cx, |d, cx| d.save_edit(window, cx)));
    assert_eq!(stored(cx), Some(true), "Save never unticks Confirm commits by itself");
    // Autocommit ticked in a terminal while Edit is open: that is kept.
    let view = open_in(cx, window, Mode::Edit(p.id, Some(Section::Safety)));
    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.set_confirm_commits(p.id, false, cx)));
    act(cx, window, |window, cx| view.update(cx, |d, cx| d.save_edit(window, cx)));
    assert_eq!(stored(cx), Some(false), "the user's tick, as it was at Save");
}

/// Board AC: the Safety page is one group of the connection's own
/// settings, in order: Read-only, Reconnect, Row limit, Statement timeout,
/// Keep results. No agent settings, no Confirm commits (commits follow the
/// Autocommit tick); Production says its Reconnect default in the hint.
#[gpui_kit::test]
fn the_safety_page_is_one_group_without_agents_or_confirm_commits(cx: &mut TestAppContext) {
    let window = setup(cx);
    let mut p = ConnectionProfile::new(Engine::Postgres);
    p.name = "Prod Postgres".into();
    p.host = "db.internal".into();
    p.database = "shop".into();
    p.environment = Some(jnana_db::Environment::Production);
    store(cx, &p);
    open_in(cx, window, Mode::Edit(p.id, Some(Section::Safety)));
    look(cx, window, |window, _| {
        assert!(window.try_find("safety-group").is_some(), "one group");
        let rows = [
            ("safety-read-only", "Read-only"),
            ("safety-reconnect", "Reconnect after a lost session"),
            ("safety-row-limit", "Row limit"),
            ("safety-timeout", "Statement timeout"),
        ];
        let mut tops = Vec::new();
        for (id, label) in rows {
            let row = window.find(id);
            assert_eq!(row.label(), Some(label), "{id}");
            tops.push(row.bounds().top());
        }
        assert!(tops.windows(2).all(|w| w[0] < w[1]), "in order: {tops:?}");
        // Keep results went with Result history (phase 23).
        for gone in ["confirm-commits", "agent-access", "safety-keep-results", "keep-results"] {
            assert!(window.try_find(gone).is_none(), "{gone} is gone");
        }
        assert!(window.try_find("safety-reconnect-info").is_some(), "Reconnect's ⓘ holds its sentences");
    });
}

/// Edit connection at Safety shows Safety without scrolling: since phase
/// 11 it is a page of its own.
#[gpui_kit::test]
fn edit_at_safety_shows_safety_without_scrolling(cx: &mut TestAppContext) {
    let window = setup(cx);
    let profile = saved_read_only(cx, "nfs-pg-scroll", Engine::Postgres);
    open_in(cx, window, Mode::Edit(profile.id, Some(Section::Safety)));
    look(cx, window, |window, _| {
        let enforced = window.try_find("read-only-enforced").expect("the Safety section is open");
        assert!(enforced.visible(), "Safety is in view on open: {:?}", enforced.bounds());
    });
}

/// Phase 15d: a saved Oracle connection, `APP@localhost:1521/FREEPDB1`.
fn saved_oracle(cx: &mut TestAppContext, name: &str) -> ConnectionProfile {
    let mut p = ConnectionProfile::new(Engine::Oracle);
    p.name = name.into();
    p.host = "localhost".into();
    p.port = 1521;
    p.database = "FREEPDB1".into();
    p.user = "APP".into();
    store(cx, &p);
    p
}

/// New connection with a string for a saved one says so in the band with
/// Open {name} and Save anyway, and no Connect; Save anyway keeps a second
/// copy and records the pair as kept both (decision 16).
#[gpui_kit::test]
fn new_for_a_saved_connection_offers_open_and_save_anyway(cx: &mut TestAppContext) {
    let (window, view) = open(cx, Mode::New);
    let local = saved_oracle(cx, "Local Oracle");
    act(cx, window, |window, cx| view.update(cx, |d, cx| d.paste_text("oracle://app@localhost:1521/FREEPDB1", window, cx)));
    let line = view.read_with(cx, |d, cx| d.twin(cx)).expect("the line");
    assert_eq!(line.lead, "Already saved as Local Oracle.");
    assert_eq!(line.detail, "Same database and user (Oracle users ignore case).");
    look(cx, window, |window, _| {
        assert!(window.try_find("twin-line").is_some());
        assert!(window.try_find("open-twin").is_some() && window.try_find("save-anyway").is_some());
        assert!(window.try_find("connect").is_none(), "Connect gives way to Open");
    });
    act(cx, window, |window, cx| window.click("save-anyway", cx));
    let (count, kept) = cx.update(|cx| {
        let s = ProfileStore::global(cx).read(cx);
        let copy = s.profiles().iter().find(|p| p.id != local.id).map(|p| p.id).expect("a second copy");
        (s.profiles().len(), s.links().is_kept_both(local.id, copy))
    });
    assert_eq!(count, 2);
    assert!(kept, "the pair is kept both");
}

/// Edit never names the connection being edited.
#[gpui_kit::test]
fn edit_has_no_line_about_itself(cx: &mut TestAppContext) {
    let window = setup(cx);
    let local = saved_oracle(cx, "Local Oracle");
    let view = open_in(cx, window, Mode::Edit(local.id, None));
    assert!(view.read_with(cx, |d, cx| d.twin(cx)).is_none());
}

/// Duplicate… unchanged: the nudge, the usual buttons; saving records the
/// pair as kept both.
#[gpui_kit::test]
fn an_unchanged_duplicate_shows_the_nudge(cx: &mut TestAppContext) {
    let window = setup(cx);
    let local = saved_oracle(cx, "Ledger");
    let view = open_in(cx, window, Mode::Duplicate(local.id));
    let line = view.read_with(cx, |d, cx| d.twin(cx)).expect("the nudge");
    assert_eq!(line.lead, "Same database and user as Ledger.");
    assert_eq!(line.detail, super::twin::DUPLICATE_DETAIL);
    look(cx, window, |window, _| {
        assert!(window.try_find("test-only").is_some() && window.try_find("connect").is_some(), "the buttons stay");
        assert!(window.try_find("open-twin").is_none());
    });
    act(cx, window, |window, cx| view.update(cx, |d, cx| d.save_without_connecting(window, cx)));
    let kept = cx.update(|cx| {
        let s = ProfileStore::global(cx).read(cx);
        let copy = s.profiles().iter().find(|p| p.id != local.id).map(|p| p.id).expect("the copy");
        s.links().is_kept_both(local.id, copy)
    });
    assert!(kept);
}
