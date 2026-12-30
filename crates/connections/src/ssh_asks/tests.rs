//! Headless tests of the SSH cards and of which may open, with a stand-in
//! for the layer below: questions said by hand, answers written down.
//!
//! Not here: asking and answering for real (`jnana_db`'s own tests).

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::component::WindowExt as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Context, IntoElement, Render, TestAppContext, Window, div,
};
use jnana_db::{SshAnswer, SshAnswered, SshPrompt, SshQuestion, SshServer, SshWaiting};
use uuid::Uuid;

use super::*;

struct Blank;

impl Render for Blank {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

type Answers = Rc<RefCell<Vec<(u64, SshAnswer)>>>;

fn server(host: &str) -> SshServer {
    SshServer { host: host.into(), port: 22, reached: "directly, as the first SSH host".into(), hop: 0 }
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
    let (handle, _) = cx.update(|cx| gpui_kit::open_window(Default::default(), cx, |_, cx| cx.new(|_| Blank)).expect("open the test window"));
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

/// A new server: the three answers, and ↵ agrees to nothing.
#[gpui_kit::test]
fn a_new_server_is_asked_about_and_return_never_agrees(cx: &mut TestAppContext) {
    let (window, answers) = open(cx, vec![new_server(1, true)]);
    act(cx, window, attend);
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
    act(cx, window, |window, _| {
        assert!(window.try_find("ssh-ask").is_some() && window.try_find("ssh-facts").is_none(), "one card");
    });
    cx.simulate_input(window, "493817");
    cx.run_until_parked();
    act(cx, window, |window, _| assert_eq!(window.find("ssh-answer-0").value(), None, "masked"));
    act(cx, window, |window, cx| window.press("enter", cx));
    assert_eq!(*answers.borrow(), [(3, SshAnswer::Texts(vec![jnana_db::SshSecret::new("493817")]))]);
    act(cx, window, |window, _| assert!(window.try_find("ssh-facts").is_some(), "then the next"));
}

#[test]
fn the_places_that_wait_say_what_and_offer_the_way() {
    let mut parked = new_server(5, false);
    assert_eq!((row_words(&parked), button_words(&parked)), ("bastion.example.com is new: do you trust it?".to_string(), "Answer…"));
    assert_eq!(strip_words(&parked, false), "Not connected: bastion.example.com is new, and waits for your answer.");
    parked.stopped = true;
    assert_eq!(button_words(&parked), "Try again");
    assert_eq!(strip_words(&parked, false), "Not connected: bastion.example.com stopped waiting for your answer.");
}
