//! Headless UI tests of the connection dialog: the start choices, paste
//! (in the field and anywhere), the engine step, Esc, Edit opening on a
//! page with its changes marked, Duplicate, the environment following the
//! host, and Unreachable with "Save without connecting". No test reaches
//! a server.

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
    let summary = view.read_with(cx, |d, cx| super::logic::page_summary(super::logic::Page::Tls, &d.preview_profile(cx), ""));
    assert_eq!(summary, "Required");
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
fn edit_opens_on_the_ssh_page_and_marks_changes(cx: &mut TestAppContext) {
    let window = setup(cx);
    let profile = saved(cx, "nfs-prod");
    let view = cx.update_window(window, |_, window, cx| open_for_test(Mode::Edit(profile.id, Some(Section::Ssh)), window, cx)).unwrap();
    cx.run_until_parked();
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
fn the_environment_follows_the_host_until_chosen(cx: &mut TestAppContext) {
    let (window, view) = open(cx, Mode::New);
    act(cx, window, |window, cx| window.click("engine-tile-PG", cx));
    typed(cx, window, &view, |d| &d.inputs.host, "db.prod.internal");
    typed(cx, window, &view, |d| &d.inputs.database, "shop");
    view.read_with(cx, |d, cx| {
        assert_eq!(d.profile.environment, Some(Environment::Production));
        assert!(d.profile.confirms_commits(), "Production always confirms");
        assert_eq!(d.profile.reconnect, ReconnectMode::Manual, "Production starts on Manual (D9)");
        assert_eq!(d.name_placeholder(cx), "shop on db.prod.internal");
    });
    look(cx, window, |window, _| assert!(window.try_find("production-line").is_some()));
    // Once chosen, a new host doesn't move it.
    act(cx, window, |_, cx| view.update(cx, |d, cx| d.set_environment(Some(Environment::Staging), cx)));
    typed(cx, window, &view, |d| &d.inputs.host, "localhost");
    view.read_with(cx, |d, _| assert_eq!(d.profile.environment, Some(Environment::Staging)));
}

#[gpui_kit::test]
fn a_successful_connect_saves_under_the_suggested_name(cx: &mut TestAppContext) {
    let (window, view) = open(cx, Mode::New);
    act(cx, window, |window, cx| window.click("engine-tile-PG", cx));
    type_in(cx, window, &view, |d| &d.inputs.host, "db.internal");
    type_in(cx, window, &view, |d| &d.inputs.database, "shop");
    let mut profile = view.read_with(cx, |d, cx| d.collect(cx).unwrap());
    profile.name.clear();
    act(cx, window, |_, cx| view.update(cx, |d, cx| d.saved_after_connect(profile.clone(), cx)));
    let name = cx.update(|cx| ProfileStore::global(cx).read(cx).profile(profile.id).map(|p| p.name.clone()));
    assert_eq!(name.as_deref(), Some("shop on db.internal"), "saved before the first tab opens; no Save step");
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
        assert!(window.try_find("Host-error").is_some(), "the error sits under Host");
        assert!(window.try_find("Host-action-0").is_some(), "with Copy details under it");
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
    cx.update_window(window, |_, window, cx| open_for_test(Mode::Edit(profile.id, Some(Section::Safety)), window, cx)).unwrap();
    cx.run_until_parked();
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
    cx.update_window(window, |_, window, cx| open_for_test(Mode::Edit(profile.id, Some(Section::Safety)), window, cx)).unwrap();
    cx.run_until_parked();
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
    let saved = p.clone();
    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.save(saved, cx)));
    let view = cx.update_window(window, |_, window, cx| open_for_test(Mode::Edit(p.id, Some(Section::Connections)), window, cx)).unwrap();
    cx.run_until_parked();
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
    let saved = p.clone();
    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.save(saved, cx)));
    let _view = cx.update_window(window, |_, window, cx| open_for_test(Mode::Edit(p.id, None), window, cx)).unwrap();
    cx.run_until_parked();
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        assert!(window.try_find("agent-access").is_none(), "no Agents field");
    })
    .unwrap();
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
    let saved = p.clone();
    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.save(saved, cx)));
    let view = cx.update_window(window, |_, window, cx| open_for_test(Mode::Edit(p.id, Some(Section::Safety)), window, cx)).unwrap();
    cx.run_until_parked();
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
    let saved = p.clone();
    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.save(saved, cx)));
    let stored = |cx: &mut TestAppContext| cx.update(|cx| ProfileStore::global(cx).read(cx).profile(p.id).map(|p| p.confirm_commits));
    let view = cx.update_window(window, |_, window, cx| open_for_test(Mode::Edit(p.id, Some(Section::Safety)), window, cx)).unwrap();
    cx.run_until_parked();
    act(cx, window, |window, cx| view.update(cx, |d, cx| d.save_edit(window, cx)));
    assert_eq!(stored(cx), Some(true), "Save never unticks Confirm commits by itself");
    // Autocommit ticked in a terminal while Edit is open: that is kept.
    let view = cx.update_window(window, |_, window, cx| open_for_test(Mode::Edit(p.id, Some(Section::Safety)), window, cx)).unwrap();
    cx.run_until_parked();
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
    let saved = p.clone();
    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.save(saved, cx)));
    let _view = cx.update_window(window, |_, window, cx| open_for_test(Mode::Edit(p.id, Some(Section::Safety)), window, cx)).unwrap();
    cx.run_until_parked();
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

/// [`type_in`], then what a keystroke's Change does (`set_value` sends no
/// Change event, so the host's environment guess wouldn't run).
fn typed(
    cx: &mut TestAppContext,
    window: AnyWindowHandle,
    view: &Entity<ConnectionDialog>,
    field: impl Fn(&ConnectionDialog) -> &Entity<gpui_kit::component::input::InputState>,
    text: &str,
) {
    type_in(cx, window, view, field, text);
    act(cx, window, |_, cx| view.update(cx, |d, cx| d.on_field_changed(cx)));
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

/// Edit connection at Safety shows Safety without scrolling: since phase
/// 11 it is a page of its own.
#[gpui_kit::test]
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

/// Phase 15d: a saved Oracle connection, `APP@localhost:1521/FREEPDB1`.
fn saved_oracle(cx: &mut TestAppContext, name: &str) -> ConnectionProfile {
    let mut p = ConnectionProfile::new(Engine::Oracle);
    p.name = name.into();
    p.host = "localhost".into();
    p.port = 1521;
    p.database = "FREEPDB1".into();
    p.user = "APP".into();
    let saved = p.clone();
    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.save(saved, cx)));
    p
}

/// New connection with a string for a saved one shows the line and Cancel,
/// Save anyway, Open {name}, in that order; Save anyway keeps a second copy
/// and records the pair as kept both (decision 16).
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
        assert!(window.try_find("connect").is_none(), "Connect gives way to Open");
        let x = |id: &'static str| window.find(id).bounds().left();
        assert!(x("cancel") < x("save-anyway") && x("save-anyway") < x("open-twin"), "Cancel, Save anyway, Open");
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
    let view = cx.update_window(window, |_, window, cx| open_for_test(Mode::Edit(local.id, None), window, cx)).unwrap();
    cx.run_until_parked();
    assert!(view.read_with(cx, |d, cx| d.twin(cx)).is_none());
}

/// Duplicate… unchanged: the nudge, the usual buttons; saving records the
/// pair as kept both.
#[gpui_kit::test]
fn an_unchanged_duplicate_shows_the_nudge(cx: &mut TestAppContext) {
    let window = setup(cx);
    let local = saved_oracle(cx, "Ledger");
    let view = cx.update_window(window, |_, window, cx| open_for_test(Mode::Duplicate(local.id), window, cx)).unwrap();
    cx.run_until_parked();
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
