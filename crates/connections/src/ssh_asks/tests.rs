//! Headless tests of the SSH cards and of which may open, with a stand-in
//! for the layer below: questions said by hand, answers written down.
//!
//! Not here: asking and answering for real (`jnana_db`'s own tests).

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, TestAppContext, Window, div,
};
use jnana_db::{ConnectionProfile, Engine, SshAnswer, SshAnswered, SshAuth, SshPrompt, SshQuestion, SshSecret, SshServer, SshTunnel, SshWaiting, SshWorked};
use uuid::Uuid;

use super::*;
use crate::ProfileStore;

/// A window with one text field, not focused unless a test does it.
struct Blank(Entity<InputState>);

impl Render for Blank {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().child(Input::new(&self.0).id("elsewhere"))
    }
}

type Answers = Rc<RefCell<Vec<(u64, SshAnswer)>>>;

fn server(host: &str) -> SshServer {
    SshServer { host: host.into(), port: 22, reached: "directly".into(), hop: 0 }
}

fn waiting(id: u64, question: SshQuestion, live: bool) -> SshWaiting {
    SshWaiting { id, profile: Uuid::new_v4(), connection: "Shop".into(), question, live, stopped: false }
}

fn new_server(id: u64, live: bool) -> SshWaiting {
    let question = SshQuestion::NewServer {
        server: server("bastion.example.com"),
        key_type: "ED25519".into(),
        fingerprint: "SHA256:made-up".into(),
        known_hosts: "/home/dana/.ssh/known_hosts".into(),
    };
    waiting(id, question, live)
}

fn code(id: u64) -> SshWaiting {
    let question = SshQuestion::ServerAsks {
        server: server("bastion.example.com"),
        name: String::new(),
        instructions: String::new(),
        prompts: vec![SshPrompt { text: "Verification code:".into(), echo: false }],
        again: false,
    };
    waiting(id, question, true)
}

/// A window, and the desk said by hand: `list` waits, answers are kept.
fn open(cx: &mut TestAppContext, list: Vec<SshWaiting>) -> (AnyWindowHandle, Answers) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        jnana_ui::init(cx);
        crate::model::init_for_test(cx);
        cx.set_reduce_motion(true);
    });
    let (handle, _) = cx.update(|cx| gpui_kit::open_window(Default::default(), cx, |window, cx| cx.new(|cx| Blank(cx.new(|cx| InputState::new(window, cx))))).expect("open the test window"));
    let answers: Answers = Default::default();
    let kept = answers.clone();
    cx.update(|cx| {
        SshAsks::global(cx).update(cx, |asks, cx| {
            let answer = Rc::new(move |id, answer| {
                kept.borrow_mut().push((id, answer));
                Ok(SshAnswered::Sent)
            });
            asks.stand_in(list, answer, Rc::new(|_| {}), cx);
        })
    });
    cx.run_until_parked();
    (handle.into(), answers)
}

fn act(cx: &mut TestAppContext, window: AnyWindowHandle, f: impl FnOnce(&mut Window, &mut App)) {
    cx.update_window(window, |_, window, cx| {
        window.render_frame(cx);
        f(window, cx)
    })
    .expect("the window is open");
    cx.run_until_parked();
}

/// Past the moment a new card ignores keys.
fn ready(cx: &mut TestAppContext) {
    cx.executor().advance_clock(std::time::Duration::from_secs(1));
    cx.run_until_parked();
}

/// `list` waits now, after the desk already said by hand.
fn then_waits(cx: &mut TestAppContext, list: Vec<SshWaiting>) {
    cx.update(|cx| {
        SshAsks::global(cx).update(cx, |asks, cx| {
            let (answer, dismiss) = (asks.answer.clone(), asks.dismiss.clone());
            asks.stand_in(list, answer, dismiss, cx);
        })
    });
    cx.run_until_parked();
}

/// A focused field alone holds nothing back: with no key since the press, the
/// card opens.
#[gpui_kit::test]
fn a_card_opens_over_a_focused_field_nothing_was_typed_into(cx: &mut TestAppContext) {
    let (window, _) = open(cx, Vec::new());
    act(cx, window, |window, cx| window.click("elsewhere", cx));
    cx.simulate_input(window, "select 1");
    let asked = code(8);
    cx.update(|cx| pressed(asked.profile, cx));
    cx.run_until_parked();
    then_waits(cx, vec![asked]);
    act(cx, window, attend);
    act(cx, window, |window, cx| assert!(window.has_active_dialog(cx)));
}

/// What was being typed never answers: a card ignores keys for a moment, and
/// doesn't open once the person has typed after their press.
#[gpui_kit::test]
fn typing_is_never_taken_as_an_answer(cx: &mut TestAppContext) {
    let (window, answers) = open(cx, vec![code(7)]);
    act(cx, window, attend);
    cx.simulate_input(window, "select 1");
    act(cx, window, |window, cx| window.press("enter", cx));
    assert!(answers.borrow().is_empty(), "too soon: {:?}", answers.borrow());
    ready(cx);
    act(cx, window, |window, _| assert_eq!(window.find("ssh-answer-0").value(), None));
    act(cx, window, |window, cx| window.press("escape", cx));
    assert_eq!(*answers.borrow(), [(7, SshAnswer::Cancel)], "nothing typed before went in");

    // Typed into a field elsewhere after the press: the question waits where
    // it shows.
    let asked = code(8);
    cx.update(|cx| pressed(asked.profile, cx));
    cx.run_until_parked();
    act(cx, window, |window, cx| window.click("elsewhere", cx));
    cx.simulate_input(window, "s");
    then_waits(cx, vec![asked]);
    act(cx, window, attend);
    act(cx, window, |window, cx| assert!(!window.has_active_dialog(cx)));
    cx.update(|cx| assert!(SshAsks::global(cx).read(cx).held(8)));
    act(cx, window, |window, cx| super::act(8, window, cx));
    act(cx, window, |window, cx| assert!(window.has_active_dialog(cx), "its button opens it"));
}

/// A tunnel's refusal is never answered with the database's password.
#[gpui_kit::test]
fn a_refused_tunnel_is_not_the_databases_password(cx: &mut TestAppContext) {
    let (_, _) = open(cx, Vec::new());
    let mut tunnelled = ConnectionProfile::new(Engine::Postgres);
    tunnelled.ssh = Some(SshTunnel::new("bastion.example.com", "app"));
    let direct = ConnectionProfile::new(Engine::Postgres);
    let ids = [tunnelled.id, direct.id];
    cx.update(|cx| {
        ProfileStore::global(cx).update(cx, |s, cx| {
            s.insert_for_test(tunnelled, cx);
            s.insert_for_test(direct, cx);
        });
    });
    cx.run_until_parked();
    let refused = |cx: &mut TestAppContext, id: Uuid, error: &str| {
        cx.update(|cx| {
            crate::ConnectionRegistry::global(cx).update(cx, |c, cx| {
                c.fail_for_test(id, error, std::time::SystemTime::now(), cx);
                // Without a tunnel only the database's server speaks, whatever
                // its words are.
                let tunnel = id == ids[0] && error.starts_with("bastion");
                let by = if tunnel { jnana_db::Speaker::Ssh } else { jnana_db::Speaker::Server };
                c.set_failed_by_for_test(id, by, cx);
            });
            crate::password_prompt::refused_by_tunnel(id, cx)
        })
    };
    assert!(refused(cx, ids[0], "bastion.example.com refused the sign-in. Check the user and the key or password for this host."));
    assert!(!refused(cx, ids[0], "password authentication failed for user \"app\""), "the database, through the tunnel");
    assert!(!refused(cx, ids[1], "bastion.example.com refused the sign-in."), "no tunnel");
}

/// A stand-in for the window shell: what asks for a password from inside its
/// own update, and is called back into.
struct Shell(usize);

/// "Enter password…" after a refused tunnel goes back to the one who asked
/// only after their update has ended (it crashed the app).
#[gpui_kit::test]
fn a_refused_tunnels_password_button_calls_back_after_the_press(cx: &mut TestAppContext) {
    let (window, _) = open(cx, Vec::new());
    let mut tunnelled = ConnectionProfile::new(Engine::Postgres);
    tunnelled.ssh = Some(SshTunnel::new("bastion.example.com", "app"));
    let id = tunnelled.id;
    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.insert_for_test(tunnelled, cx)));
    cx.run_until_parked();
    let shell = cx.new(|_| Shell(0));
    cx.update(|cx| {
        crate::ConnectionRegistry::global(cx).update(cx, |c, cx| {
            c.fail_for_test(id, "bastion.example.com refused the sign-in.", std::time::SystemTime::now(), cx);
            c.set_failed_by_for_test(id, jnana_db::Speaker::Ssh, cx);
        })
    });
    cx.update_window(window, |_, window, cx| {
        shell.update(cx, |_, cx| {
            let me = cx.entity().downgrade();
            crate::password_prompt::ask_password(id, window, cx, move |_, cx| {
                _ = me.update(cx, |shell, _| shell.0 += 1);
            });
        });
        // The connect it started is dropped before it runs: no server is
        // ever reached.
        crate::ConnectionRegistry::global(cx).update(cx, |c, cx| c.cancel_connect(id, cx));
    })
    .expect("the window is open");
    cx.run_until_parked();
    assert_eq!(cx.update(|cx| shell.read(cx).0), 1);
    act(cx, window, |window, cx| assert!(!window.has_active_dialog(cx), "no database password asked"));
}

/// Only Esc and the buttons answer; a click beside the card leaves it. A
/// field that hides nothing has no eye.
#[gpui_kit::test]
fn a_click_beside_the_card_leaves_it_and_only_a_hidden_field_has_an_eye(cx: &mut TestAppContext) {
    let mut asked = code(7);
    if let SshQuestion::ServerAsks { prompts, .. } = &mut asked.question {
        prompts.push(SshPrompt { text: "Account:".into(), echo: true });
    }
    let (window, answers) = open(cx, vec![asked]);
    act(cx, window, attend);
    ready(cx);
    act(cx, window, |window, _| {
        assert!(window.within("ssh-answer-0").try_find("toggle-mask").is_some(), "the code is hidden");
        assert!(window.within("ssh-answer-1").try_find("toggle-mask").is_none(), "nothing to show");
    });
    gpui_kit::VisualTestContext::from_window(window, cx).simulate_click(gpui_kit::point(gpui_kit::px(4.), gpui_kit::px(4.)), Default::default());
    cx.run_until_parked();
    act(cx, window, |window, cx| assert!(window.has_active_dialog(cx)));
    assert!(answers.borrow().is_empty(), "{:?}", answers.borrow());
}

/// Nothing typed is saved until a sign-in took it, and only into the saved
/// hop with that host, port and user.
#[gpui_kit::test]
fn a_secret_is_saved_only_after_it_signed_in_and_only_to_its_own_server(cx: &mut TestAppContext) {
    let question = SshQuestion::Password { server: server("new.example.com"), user: "dana".into(), save_hop: Some(0), again: false };
    let mut asked = waiting(9, question, true);
    let mut profile = ConnectionProfile::new(Engine::Postgres);
    profile.ssh = Some(tunnel("old.example.com"));
    asked.profile = profile.id;
    let (window, answers) = open(cx, vec![asked]);
    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.save(profile.clone(), cx)));
    act(cx, window, attend);
    ready(cx);
    cx.simulate_input(window, "made-up");
    cx.run_until_parked();
    act(cx, window, |window, cx| window.press("enter", cx));
    assert_eq!(*answers.borrow(), [(9, SshAnswer::Keep(vec![SshSecret::new("made-up")]))]);
    let saved = |cx: &mut TestAppContext| cx.update(|cx| ProfileStore::global(cx).read(cx).profile(profile.id).and_then(|p| p.ssh.as_ref().map(|s| (s.host.clone(), s.secret.clone()))));
    assert_eq!(saved(cx), Some(("old.example.com".into(), String::new())), "nothing saved yet");

    // It signs in, to the new host: never into the old server's hop.
    let worked = SshWorked { profile: profile.id, hop: 0, host: "new.example.com".into(), port: 22, user: "dana".into(), secret: SshSecret::new("made-up") };
    cx.update(|cx| accept(vec![worked], cx));
    assert_eq!(saved(cx), Some(("old.example.com".into(), String::new())));
    // Saved with the new host, it takes the secret along.
    let mut edited = profile.clone();
    edited.ssh = Some(tunnel("new.example.com"));
    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.save(edited, cx)));
    assert_eq!(saved(cx), Some(("new.example.com".into(), "made-up".into())));
}

fn tunnel(host: &str) -> SshTunnel {
    SshTunnel { host: host.into(), port: 22, port_given: Some(false), user: "dana".into(), auth: SshAuth::Password, secret: String::new(), jumps: Vec::new() }
}

/// A new server: the three answers, and ↵ agrees to nothing.
#[gpui_kit::test]
fn a_new_server_is_asked_about_and_return_never_agrees(cx: &mut TestAppContext) {
    let (window, answers) = open(cx, vec![new_server(1, true)]);
    act(cx, window, attend);
    ready(cx);
    act(cx, window, |window, cx| {
        assert!(window.has_active_dialog(cx));
        for id in ["ssh-card-quiet", "ssh-card-other", "ssh-card-primary"] {
            assert!(window.try_find(id).is_some(), "{id}");
        }
    });
    act(cx, window, |window, cx| window.press("enter", cx));
    assert!(answers.borrow().iter().all(|(_, a)| *a == SshAnswer::Cancel), "{:?}", answers.borrow());
    if answers.borrow().is_empty() {
        act(cx, window, |window, cx| window.click("ssh-card-primary", cx));
        assert_eq!(*answers.borrow(), [(1, SshAnswer::Trust)]);
    }
}

/// Running a program is agreed to with its button, never with ↵.
#[gpui_kit::test]
fn return_never_allows_a_program(cx: &mut TestAppContext) {
    let question = SshQuestion::Program {
        server: server("bastion.example.com"),
        command: "/opt/homebrew/bin/cloudflared access ssh --hostname bastion.example.com".into(),
        program: "cloudflared".into(),
        file: "/home/dana/.ssh/config".into(),
        line: 14,
        before: None,
    };
    let (window, answers) = open(cx, vec![waiting(6, question, true)]);
    act(cx, window, attend);
    ready(cx);
    act(cx, window, |window, cx| window.press("enter", cx));
    assert!(answers.borrow().iter().all(|(_, a)| *a == SshAnswer::Cancel), "{:?}", answers.borrow());
}

/// Nothing nobody pressed for opens by itself; its button opens it.
#[gpui_kit::test]
fn a_parked_question_waits_for_its_button(cx: &mut TestAppContext) {
    let (window, answers) = open(cx, vec![new_server(2, false)]);
    act(cx, window, attend);
    act(cx, window, |window, cx| assert!(!window.has_active_dialog(cx)));
    act(cx, window, |window, cx| super::act(2, window, cx));
    ready(cx);
    act(cx, window, |window, cx| assert!(window.has_active_dialog(cx)));
    act(cx, window, |window, cx| window.press("escape", cx));
    assert_eq!(*answers.borrow(), [(2, SshAnswer::Cancel)], "Esc cancels");
}

/// Two questions: one card, then the next. A code is sent with ↵ and is
/// never in the tree.
#[gpui_kit::test]
fn a_code_is_typed_unseen_and_only_one_card_is_up(cx: &mut TestAppContext) {
    let (window, answers) = open(cx, vec![code(3), new_server(4, true)]);
    act(cx, window, attend);
    act(cx, window, attend);
    ready(cx);
    act(cx, window, |window, _| {
        assert!(window.try_find("ssh-ask").is_some() && window.try_find("ssh-facts-label-0").is_none(), "one card");
    });
    cx.simulate_input(window, "493817");
    cx.run_until_parked();
    act(cx, window, |window, _| assert_eq!(window.find("ssh-answer-0").value(), None, "masked"));
    act(cx, window, |window, cx| window.press("enter", cx));
    assert_eq!(*answers.borrow(), [(3, SshAnswer::Texts(vec![jnana_db::SshSecret::new("493817")]))]);
    // The list itself has no element of its own: its labels do.
    act(cx, window, |window, _| assert!(window.try_find("ssh-facts-label-0").is_some(), "then the next"));
}

#[test]
fn the_places_that_wait_say_what_and_offer_the_way() {
    let mut parked = new_server(5, false);
    assert_eq!((row_words(&parked), button_words(&parked)), ("bastion.example.com is new: do you trust it?".to_string(), "Answer…"));
    assert_eq!(strip_words(&parked, false, false), "Not connected: bastion.example.com is new, and waits for your answer.");
    assert!(strip_words(&parked, false, true).ends_with("It didn’t open over what you were typing."));
    parked.stopped = true;
    assert_eq!(button_words(&parked), "Try again");
    assert_eq!(strip_words(&parked, false, false), "Not connected: bastion.example.com stopped waiting for your answer.");
}
