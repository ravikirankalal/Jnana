//! Headless UI tests of the connection dialog: the start choices, paste
//! (in the field and anywhere), the engine step, Esc, Edit opening on a
//! section with its Changes list, Duplicate, the Save step's guesses, and
//! Unreachable with "Save without connecting". No test reaches a server.

use std::path::PathBuf;
use std::sync::OnceLock;

use gpui_kit::component::WindowExt as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, AppContext as _, Bounds, Styled as _, ClipboardItem, Context, Entity, IntoElement, Render, TestAppContext, Window,
    WindowBounds, WindowOptions, div, px, size,
};
use jnana_db::{ConnectionProfile, Engine, Environment, ReconnectMode, SshTunnel, TlsMode};

use super::{Attempt, ConnectionDialog, Kind, Mode, Origin, Row, Section, Step, open_for_test};
use crate::{ConnectionRegistry, ProfileStore};
use crate::core_api::{ConnectError, ConnectErrorKind, Stage};

struct Blank;

impl Render for Blank {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full()
    }
}

fn setup(cx: &mut TestAppContext) -> AnyWindowHandle {
    static CONFIG: OnceLock<PathBuf> = OnceLock::new();
    CONFIG.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("jnana-dialog-tests-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).expect("create a temp folder");
        // SAFETY: set once, before any App of this process reads them.
        unsafe {
            std::env::set_var("JNANA_CONFIG_DIR", &dir);
            std::env::set_var("JNANA_NO_KEYCHAIN", "1");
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
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(Default::default(), size(px(1440.), px(900.))))),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |_, cx| cx.new(|_| Blank)).expect("open the test window")
    });
    handle.into()
}

fn open(cx: &mut TestAppContext, mode: Mode) -> (AnyWindowHandle, Entity<ConnectionDialog>) {
    let window = setup(cx);
    let view = cx.update_window(window, |_, window, cx| open_for_test(mode, window, cx)).unwrap();
    cx.run_until_parked();
    (window, view)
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

fn value(cx: &mut TestAppContext, view: &Entity<ConnectionDialog>, f: impl Fn(&ConnectionDialog) -> &Entity<gpui_kit::component::input::InputState>) -> String {
    view.read_with(cx, |d, cx| f(d).read(cx).value().to_string())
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
    let saved = p.clone();
    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.save(saved, cx)));
    p
}

#[gpui_kit::test]
fn start_offers_paste_engines_find_and_manual(cx: &mut TestAppContext) {
    let (window, view) = open(cx, Mode::New);
    look(cx, window, |window, _| {
        assert!(window.find("paste").focused() == Some(true), "the paste field has focus");
        for id in ["engine-tile-PG", "engine-tile-MY", "engine-tile-OR", "find-local", "enter-manually", "cancel"] {
            assert!(window.try_find(id).is_some(), "{id} is shown");
        }
        assert!(window.try_find("back").is_none(), "Start has no Back");
    });
    assert_eq!(view.read_with(cx, |d, _| d.step), Step::Start);
}

#[gpui_kit::test]
fn an_engine_tile_opens_the_empty_form_with_host_focused(cx: &mut TestAppContext) {
    let (window, view) = open(cx, Mode::New);
    act(cx, window, |window, cx| window.click("engine-tile-PG", cx));
    view.read_with(cx, |d, _| {
        assert_eq!(d.step, Step::Form);
        assert_eq!(d.origin, Origin::Manual);
        assert_eq!(d.profile.engine, Engine::Postgres);
    });
    look(cx, window, |window, _| {
        assert_eq!(window.find("host").focused(), Some(true));
        assert!(window.try_find("connect").is_some() && window.try_find("test-only").is_some());
        assert!(window.try_find("preview").is_some(), "the live connection string");
    });
    // Back returns to Start.
    act(cx, window, |window, cx| window.click("back", cx));
    assert_eq!(view.read_with(cx, |d, _| d.step), Step::Start);
}

#[gpui_kit::test]
fn enter_details_manually_asks_for_the_engine_first(cx: &mut TestAppContext) {
    let (window, view) = open(cx, Mode::New);
    act(cx, window, |window, cx| window.click("enter-manually", cx));
    assert_eq!(view.read_with(cx, |d, _| d.step), Step::Engine);
    act(cx, window, |window, cx| window.click("engine-MY", cx));
    view.read_with(cx, |d, _| {
        assert_eq!(d.step, Step::Form);
        assert_eq!(d.profile.engine, Engine::MySql);
        assert_eq!(d.profile.tls_mode, TlsMode::Prefer);
    });
    act(cx, window, |window, cx| window.click("back", cx));
    assert_eq!(view.read_with(cx, |d, _| d.step), Step::Engine, "Back from the form goes to the engine step");
}

#[gpui_kit::test]
fn a_pasted_string_fills_the_form_and_leaves_the_password(cx: &mut TestAppContext) {
    let (window, view) = open(cx, Mode::New);
    act(cx, window, |window, cx| {
        view.update(cx, |d, cx| d.paste_text("postgres://jnana@db.prod.internal:5432/shop?sslmode=require", window, cx))
    });
    view.read_with(cx, |d, _| {
        assert_eq!(d.step, Step::Form);
        assert_eq!(d.origin, Origin::Paste);
        assert_eq!(d.profile.tls_mode, TlsMode::Require);
        assert_eq!(d.port, Some(5432));
    });
    assert_eq!(value(cx, &view, |d| &d.inputs.host), "db.prod.internal");
    assert_eq!(value(cx, &view, |d| &d.inputs.user), "jnana");
    let preview = view.read_with(cx, |d, cx| super::logic::preview(&d.preview_profile(cx)));
    assert_eq!(preview, "postgres://jnana@db.prod.internal:5432/shop?sslmode=require");
    let summary = view.read_with(cx, |d, cx| super::logic::advanced_summary(&d.preview_profile(cx)));
    assert_eq!(summary, "TLS required");
    look(cx, window, |window, _| {
        assert_eq!(window.find("password").focused(), Some(true), "only the password is left");
        assert!(window.try_find("filled-note").is_some());
    });
}

#[gpui_kit::test]
fn pasting_anywhere_in_the_empty_dialog_lands_in_the_form(cx: &mut TestAppContext) {
    let (window, view) = open(cx, Mode::New);
    act(cx, window, |window, cx| window.click("enter-manually", cx));
    cx.write_to_clipboard(ClipboardItem::new_string("mysql -h 10.0.4.12 -P 3307 -u legacy crm".into()));
    act(cx, window, |window, cx| window.press("secondary-v", cx));
    view.read_with(cx, |d, _| {
        assert_eq!(d.step, Step::Form);
        assert_eq!(d.profile.engine, Engine::MySql);
        assert_eq!(d.port, Some(3307));
    });
    assert_eq!(value(cx, &view, |d| &d.inputs.database), "crm");
}

#[gpui_kit::test]
fn a_string_that_cant_be_read_says_why_and_stays_on_start(cx: &mut TestAppContext) {
    let (window, view) = open(cx, Mode::New);
    act(cx, window, |window, cx| view.update(cx, |d, cx| d.paste_text("hello there", window, cx)));
    assert_eq!(view.read_with(cx, |d, _| d.step), Step::Start);
}

#[gpui_kit::test]
fn escape_closes_the_dialog(cx: &mut TestAppContext) {
    let (window, _) = open(cx, Mode::New);
    assert!(look(cx, window, |window, cx| window.has_active_dialog(cx)));
    act(cx, window, |window, cx| window.press("escape", cx));
    assert!(!look(cx, window, |window, cx| window.has_active_dialog(cx)));
}

#[gpui_kit::test]
fn edit_opens_on_the_ssh_section_and_lists_changes(cx: &mut TestAppContext) {
    let window = setup(cx);
    let profile = saved(cx, "nfs-prod");
    let view = cx.update_window(window, |_, window, cx| open_for_test(Mode::Edit(profile.id, Some(Section::Ssh)), window, cx)).unwrap();
    cx.run_until_parked();
    view.read_with(cx, |d, _| {
        assert!(matches!(d.kind, Kind::Edit { .. }));
        assert!(d.advanced_open);
        assert_eq!(d.open_section, Some(super::logic::SectionKey::Ssh));
    });
    look(cx, window, |window, _| {
        assert_eq!(window.find("ssh-host").focused(), Some(true));
        assert!(window.try_find("changes").is_none(), "nothing changed yet");
        assert!(window.try_find("save").is_some() && window.try_find("more").is_some());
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
    look(cx, window, |window, _| assert!(window.try_find("changes").is_some()));
    // Save writes it.
    act(cx, window, |window, cx| window.click("save", cx));
    let host = cx.update(|cx| ConnectionRegistry::global(cx).read(cx).profile(profile.id).and_then(|p| p.ssh.clone()).map(|s| s.host));
    assert_eq!(host.as_deref(), Some("bastion-2.nfs.internal"));
}

#[gpui_kit::test]
fn duplicate_copies_everything_but_the_password(cx: &mut TestAppContext) {
    let window = setup(cx);
    let profile = saved(cx, "nfs-prod");
    let view = cx.update_window(window, |_, window, cx| open_for_test(Mode::Duplicate(profile.id), window, cx)).unwrap();
    cx.run_until_parked();
    view.read_with(cx, |d, _| {
        assert!(matches!(d.kind, Kind::Duplicate { .. }));
        assert_ne!(d.profile.id, profile.id);
        assert_eq!(d.profile.tls_mode, TlsMode::VerifyFull);
        assert!(d.ssh_on);
    });
    assert_eq!(value(cx, &view, |d| &d.inputs.name), "nfs-prod copy");
    assert_eq!(value(cx, &view, |d| &d.inputs.password), "");
    look(cx, window, |window, _| assert_eq!(window.find("host").focused(), Some(true)));
}

#[gpui_kit::test]
fn save_guesses_production_and_confirms_commits(cx: &mut TestAppContext) {
    let (window, view) = open(cx, Mode::New);
    let mut p = ConnectionProfile::new(Engine::Postgres);
    p.host = "db.prod.internal".into();
    p.database = "shop".into();
    act(cx, window, |_, cx| view.update(cx, |d, cx| d.enter_save(&p, cx)));
    look(cx, window, |window, _| assert_eq!(window.find("save-name").focused(), Some(true)));
    assert_eq!(value(cx, &view, |d| &d.inputs.save_name), "shop on db.prod.internal");
    view.read_with(cx, |d, _| {
        assert_eq!(d.step, Step::SaveAs);
        assert_eq!(d.profile.environment, Some(Environment::Production));
        assert!(d.profile.confirm_commits);
        assert_eq!(d.profile.reconnect, ReconnectMode::Manual, "Production starts on Manual (D9)");
    });
    look(cx, window, |window, _| assert!(window.try_find("production-line").is_some()));
}

#[gpui_kit::test]
fn unreachable_keeps_the_details_and_offers_save_without_connecting(cx: &mut TestAppContext) {
    let (window, view) = open(cx, Mode::New);
    act(cx, window, |window, cx| window.click("engine-tile-PG", cx));
    act(cx, window, |window, cx| {
        let host = view.read(cx).inputs.host.clone();
        host.update(cx, |s, cx| s.set_value("db.prod.internal", window, cx));
    });
    let profile = view.read_with(cx, |d, cx| d.collect(cx).unwrap());
    act(cx, window, |_, cx| {
        view.update(cx, |d, cx| {
            let rows = crate::core_api::stages(&profile).into_iter().map(|stage| Row { stage, state: None }).collect();
            d.attempt = Attempt::Running { rows, test_only: false };
            let error = ConnectError {
                stage: Stage::Reach { host: "db.prod.internal".into(), port: 5432 },
                kind: ConnectErrorKind::Unreachable,
                title: "Can’t reach db.prod.internal:5432.".into(),
                hint: "No answer within 5 s.".into(),
                message: "timed out".into(),
                fix: None,
            };
            d.finish_connect(profile.clone(), Err(error), std::time::Duration::from_secs(5), cx);
        })
    });
    look(cx, window, |window, _| {
        assert!(window.try_find("checklist").is_some());
        assert!(window.try_find("error-Host").is_some(), "the error sits under Host");
        assert!(window.try_find("save-without-connecting").is_some());
        assert_eq!(window.find("host").value(), Some("db.prod.internal"), "details are kept");
    });
    act(cx, window, |window, cx| window.click("save-without-connecting", cx));
    let (name, status) = cx.update(|cx| {
        let c = ConnectionRegistry::global(cx).read(cx);
        let p = c.profile(profile.id).cloned().expect("saved");
        (p.name, c.status(profile.id))
    });
    assert_eq!(name, "db.prod.internal", "the suggested name: no database, so the host");
    assert_eq!(status, crate::ConnStatus::Idle, "not connected");
    assert!(!look(cx, window, |window, cx| window.has_active_dialog(cx)));
}

fn saved_read_only(cx: &mut TestAppContext, name: &str, engine: Engine) -> ConnectionProfile {
    let mut p = ConnectionProfile::new(engine);
    p.name = name.into();
    p.host = "db.internal".into();
    p.user = "NFS_OPS".into();
    p.read_only = true;
    let saved = p.clone();
    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.save(saved, cx)));
    p
}

/// Scrolls the dialog's body down over `over`, as a user would to read
/// what follows an opened section near the bottom.
fn scroll_down(cx: &mut TestAppContext, window: AnyWindowHandle, over: &'static str) {
    let delta = gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-800.)));
    act(cx, window, |window, cx| window.scroll(over, delta, cx));
}

#[gpui_kit::test]
fn oracle_read_only_shows_the_read_only_user_advice(cx: &mut TestAppContext) {
    let window = setup(cx);
    let profile = saved_read_only(cx, "nfs-ora", Engine::Oracle);
    cx.update_window(window, |_, window, cx| open_for_test(Mode::Edit(profile.id, Some(Section::Safety)), window, cx)).unwrap();
    cx.run_until_parked();
    scroll_down(cx, window, "name");
    look(cx, window, |window, _| {
        assert!(window.try_find("oracle-read-only-advice").is_some(), "Oracle can't enforce read-only: advice shown");
        // The user name is part of the sentence, so it wraps with it.
        let guard = window.find("oracle-advice-guard");
        assert!(guard.label().is_some_and(|l| l.ends_with("This connection signs in as NFS_OPS.")), "{:?}", guard.label());
        assert!(window.try_find("read-only-enforced").is_none());
    });
    // Copy puts the example grant on the clipboard.
    act(cx, window, |window, cx| window.click("oracle-advice-copy", cx));
    let copied = cx.update(|cx| cx.read_from_clipboard().and_then(|c| c.text()));
    let copied = copied.expect("the grant was copied");
    assert!(copied.starts_with("CREATE USER nfs_ops_ro"), "{copied}");
    assert!(copied.contains("GRANT SELECT ON nfs_ops.table_name TO nfs_ops_ro;"));
}

#[gpui_kit::test]
fn postgres_read_only_says_the_server_enforces_it(cx: &mut TestAppContext) {
    let window = setup(cx);
    let profile = saved_read_only(cx, "nfs-pg", Engine::Postgres);
    cx.update_window(window, |_, window, cx| open_for_test(Mode::Edit(profile.id, Some(Section::Safety)), window, cx)).unwrap();
    cx.run_until_parked();
    scroll_down(cx, window, "name");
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

/// Edit connection › Connections (phase 5a, moved out of Safety): the
/// limit's hint is never left under the Changes panel: scrolled down, it
/// ends above the panel. The Safety section no longer holds the setting.
#[gpui_kit::test]
fn the_connections_hint_clears_the_changes_panel(cx: &mut TestAppContext) {
    let window = setup(cx);
    let mut p = ConnectionProfile::new(Engine::Postgres);
    p.name = "nfs-prod".into();
    p.host = "db.internal".into();
    p.confirm_commits = true;
    p.max_sessions = 4;
    let saved = p.clone();
    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.save(saved, cx)));
    let view = cx.update_window(window, |_, window, cx| open_for_test(Mode::Edit(p.id, Some(Section::Connections)), window, cx)).unwrap();
    cx.run_until_parked();
    // An edit: the Changes panel appears in the footer.
    act(cx, window, |_, cx| view.update(cx, |d, cx| d.set_environment(Some(Environment::Production), cx)));
    // Scroll the body down as far as it goes, over whatever field is in view.
    for _ in 0..8 {
        let over = look(cx, window, |window, _| {
            ["name", "host", "read-only", "row-limit", "statement-timeout", "pool-hint"]
                .into_iter()
                .find(|id| window.try_find(*id).is_some_and(|e| e.visible()))
        });
        let Some(over) = over else { break };
        let delta = gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-150.)));
        act(cx, window, |window, cx| window.scroll(over, delta, cx));
    }
    look(cx, window, |window, _| {
        assert!(window.try_find("sessions-hint").is_none(), "Safety no longer sets the sessions");
        let hint = window.find("pool-hint");
        let changes = window.find("changes");
        assert!(hint.visible(), "the hint scrolls into view");
        assert!(changes.visible());
        assert!(hint.bounds().bottom() <= changes.bounds().top(), "{:?} ends above {:?}", hint.bounds(), changes.bounds());
    });
}

/// Types `text` into one of the form's fields.
fn type_in(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    view: &Entity<ConnectionDialog>,
    field: impl Fn(&ConnectionDialog) -> &Entity<gpui_kit::component::input::InputState>,
    text: &str,
) {
    act(cx, window, |window, cx| {
        let input = field(view.read(cx)).clone();
        input.update(cx, |s, cx| s.set_value(text.to_string(), window, cx));
    });
}

/// What the form would save, as Connect reads it.
fn collected(cx: &mut TestAppContext, view: &Entity<ConnectionDialog>) -> ConnectionProfile {
    view.read_with(cx, |d, cx| d.collect(cx).map_err(|(_, e)| e).expect("the form reads"))
}

/// Whether a segmented choice is drawn (it registers its tabs, not itself).
/// Whether segmented choice `id` is drawn with options. `within` asserts
/// the scope exists, so this reads the snapshots: absent is `false`.
fn has_choice(window: &mut Window, id: &'static str) -> bool {
    let scope = gpui_kit::ElementId::Name(id.into());
    gpui_kit::base::test_support::snapshots(window).iter().any(|s| {
        let path = s.path();
        path.iter().position(|e| *e == scope).is_some_and(|i| path[i + 1..].contains(&gpui_kit::ElementId::Integer(0)))
    })
}

/// Module sweep: MySQL's form has an optional database and none of
/// Oracle's choices; an empty user is the engine's default.
#[gpui_kit::test]
fn mysql_has_an_optional_database_and_no_oracle_choices(cx: &mut TestAppContext) {
    let (window, view) = open(cx, Mode::New);
    act(cx, window, |window, cx| window.click("engine-tile-MY", cx));
    look(cx, window, |window, _| {
        for id in ["host", "database", "user", "password"] {
            assert!(window.try_find(id).is_some(), "{id} is shown");
        }
        assert!(window.try_find("tns-alias").is_none());
        assert!(!has_choice(window, "connect-by"), "no Service / SID / TNS choice");
        assert!(!has_choice(window, "connect-as"), "no SYSDBA choice");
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

/// Module sweep: Oracle connects by service name, SID or a TNS alias; each
/// gives its own connect string, and an alias replaces host and service.
#[gpui_kit::test]
fn oracle_connects_by_service_sid_or_tns_alias(cx: &mut TestAppContext) {
    use jnana_db::{OracleConnectAs, OracleConnectBy};
    let (window, view) = open(cx, Mode::New);
    act(cx, window, |window, cx| window.click("engine-tile-OR", cx));
    look(cx, window, |window, _| {
        assert!(has_choice(window, "connect-by"));
        assert!(has_choice(window, "connect-as"));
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
    look(cx, window, |window, _| assert!(window.try_find("database").is_some() && window.try_find("tns-alias").is_none()));
    let p = collected(cx, &view);
    assert_eq!(p.engine_settings.oracle.connect_by, OracleConnectBy::Sid);
    assert_eq!(p.ezconnect(), "db.internal:1521:FREEPDB1");

    // TNS alias: no host or service fields; the alias names them.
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
    let p = collected(cx, &view);
    assert_eq!(p.engine_settings.oracle.connect_by, OracleConnectBy::Tns("SHOP_PROD".into()));
    assert_eq!((p.host.as_str(), p.port, p.database.as_str()), ("ora.prod.internal", 1522, "SHOPPDB"));
    assert_eq!(p.ezconnect(), "SHOP_PROD");

    // Connect as SYSDBA, and back.
    act(cx, window, |_, cx| view.update(cx, |d, cx| d.set_oracle_as(true, cx)));
    assert_eq!(collected(cx, &view).engine_settings.oracle.connect_as, OracleConnectAs::Sysdba);
    act(cx, window, |_, cx| view.update(cx, |d, cx| d.set_oracle_as(false, cx)));
    assert_eq!(collected(cx, &view).engine_settings.oracle.connect_as, OracleConnectAs::Normal);
}

/// Edit connection at Safety should show Safety without scrolling. It
/// doesn't yet: the kit's Dialog scrolls its body on a handle we can't
/// reach, so nothing scrolls to the open section (module sweep). The
/// Safety tests above scroll first; this one is for the fix.
#[gpui_kit::test]
#[ignore = "known bug: Edit at a section doesn't scroll to it; the fix waits on a mockup (module sweep)"]
fn edit_at_safety_shows_safety_without_scrolling(cx: &mut TestAppContext) {
    let window = setup(cx);
    let profile = saved_read_only(cx, "nfs-pg-scroll", Engine::Postgres);
    cx.update_window(window, |_, window, cx| open_for_test(Mode::Edit(profile.id, Some(Section::Safety)), window, cx)).unwrap();
    cx.run_until_parked();
    look(cx, window, |window, _| {
        let enforced = window.try_find("read-only-enforced").expect("the Safety section is open");
        assert!(enforced.visible(), "Safety is in view on open: {:?}", enforced.bounds());
    });
}
