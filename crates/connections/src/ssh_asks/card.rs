//! The card of one SSH question, in a dialog (boards `ssh-new-server`,
//! `ssh-server-asks`, `ssh-program`): what is asked, what the answer rests
//! on, the buttons. Cancel has the keyboard where the answer agrees to
//! something, so ↵ never agrees; where something is typed the field has it
//! and ↵ sends. What is typed lives in the card and goes with it.
//!
//! Not here: the components (`jnana_ui::system`), when a card opens (the
//! parent), or what an answer does (`jnana_db`).

use std::time::{Duration, Instant};

use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{WindowExt as _, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable as _, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Subscription, Window, div, prelude::FluentBuilder as _, rems,
};
use jnana_db::{SshAnswer, SshAnswerError, SshAnswered, SshAuth, SshQuestion, SshSecret, SshWaiting};
use jnana_ui::system::{ActionCard, Caption, CopyLine, ExactText, FactList, FormField, ServerAsk};

use super::SshAsks;
use crate::ProfileStore;
use crate::core_api::tilde;

const ID_CARD: &str = "Its key is like an ID card. Once Jnana remembers it, you are warned if another server ever answers under this name.";
const CHECK: &str = "If you can, compare the fingerprint with the one its administrator gives you. Nothing secret has been sent to it yet.";
const WHOSE: &str = "The words in the frame come from the server, not from Jnana. Your answer goes only to it.";
const ASKED_AGAIN: &str = "The server asks the same again: the last answer was probably wrong, or too late.";

struct SshCard {
    waiting: SshWaiting,
    /// Each with whether what is typed is hidden.
    fields: Vec<(Entity<InputState>, bool)>,
    save: bool,
    /// Why what was agreed to couldn't be kept.
    failed: Option<SharedString>,
    /// Holds the keyboard wherever in the card it is.
    focus: FocusHandle,
    focused: bool,
    /// It answers: a moment has passed with no key.
    armed: bool,
    deadline: Instant,
    /// Nothing to ask any more, but another dialog lies over it.
    dead: bool,
    _subscriptions: Vec<Subscription>,
}

/// How long a card that has just come up ignores the person's keys.
const HEEDS_AFTER: Duration = Duration::from_millis(500);

/// Opens the card of question `id`, unless one is open.
pub(super) fn open(id: u64, window: &mut Window, cx: &mut App) {
    let asks = SshAsks::global(cx);
    // With no dialog up there is no card up, whatever was noted: one closed
    // by another's hand must not leave every later button dead.
    if asks.read(cx).open.is_some() && window.has_active_dialog(cx) {
        return;
    }
    let Some(waiting) = asks.read(cx).get(id).cloned() else { return };
    asks.update(cx, |asks, _| asks.open = Some(id));
    let card = cx.new(|cx| SshCard::new(waiting, window, cx));
    // The card's width, as `ActionCard::dialog` draws it.
    let width = rems(28.).to_pixels(window.rem_size());
    window.open_dialog(cx, move |dialog, _, _| {
        let (enter, escape, view) = (card.clone(), card.clone(), card.clone());
        dialog
            .w(width)
            .p_0()
            .gap_0()
            .close_button(false)
            // A click beside it is not an answer: Esc and the buttons are.
            .overlay_closable(false)
            // The dialog's ↵ sends what was typed and never agrees to
            // anything: the focused button is what answers a key.
            .on_ok(move |_, window, cx| {
                enter.update(cx, |card, cx| {
                    if !card.fields.is_empty() {
                        card.send(window, cx);
                    }
                });
                false
            })
            .on_cancel(move |_, window, cx| {
                escape.update(cx, |card, cx| card.answer(SshAnswer::Cancel, window, cx));
                false
            })
            .child(view)
    });
}

impl SshCard {
    fn new(waiting: SshWaiting, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let hidden: Vec<bool> = match &waiting.question {
            SshQuestion::ServerAsks { prompts, .. } => prompts.iter().map(|p| !p.echo).collect(),
            SshQuestion::Passphrase { .. } | SshQuestion::Password { .. } => vec![true],
            SshQuestion::NewServer { .. } | SshQuestion::Program { .. } => Vec::new(),
        };
        let fields: Vec<(Entity<InputState>, bool)> = hidden.iter().map(|hidden| (cx.new(|cx| InputState::new(window, cx).masked(*hidden)), *hidden)).collect();
        let mut subscriptions: Vec<Subscription> = fields
            .iter()
            .map(|(field, _)| {
                cx.subscribe_in(field, window, |this: &mut Self, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.send(window, cx);
                    }
                })
            })
            .collect();
        // Answered elsewhere, withdrawn, or the server stopped waiting: the
        // card has nothing to ask any more.
        let asks = SshAsks::global(cx);
        let id = waiting.id;
        subscriptions.push(cx.observe_in(&asks, window, move |this: &mut Self, asks, window, cx| {
            let gone = asks.read(cx).get(id).is_none_or(|w| w.stopped);
            if gone && asks.read(cx).open == Some(this.waiting.id) {
                this.close(window, cx);
            }
        }));
        // A key still held, or typed on into the card, puts off the moment
        // it starts to answer.
        subscriptions.push(cx.observe_keystrokes(|this: &mut Self, _, _, cx| {
            if !this.armed {
                this.deadline = cx.background_executor().now() + HEEDS_AFTER;
            }
        }));
        let focus = cx.focus_handle();
        let mut card = Self {
            waiting,
            fields,
            save: true,
            failed: None,
            focus,
            focused: false,
            armed: false,
            deadline: cx.background_executor().now(),
            dead: false,
            _subscriptions: subscriptions,
        };
        card.arm(window, cx);
        card
    }

    /// Closes this card's dialog. The kit closes only the dialog on top, so
    /// under another one the card waits until it has the keyboard again.
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.contains_focused(window, cx) {
            self.dead = true;
            return;
        }
        self.close_now(window, cx);
    }

    fn close_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dead = false;
        SshAsks::global(cx).update(cx, |asks, _| asks.open = None);
        window.close_dialog(cx);
        // The next one, once this card is off the screen.
        window.defer(cx, super::after_card);
    }

    fn answer(&mut self, answer: SshAnswer, window: &mut Window, cx: &mut Context<Self>) {
        if !self.armed {
            return;
        }
        let (id, profile) = (self.waiting.id, self.waiting.profile);
        let asks = SshAsks::global(cx);
        let send = asks.read(cx).answer.clone();
        let cancelled = answer == SshAnswer::Cancel;
        match send(id, answer) {
            Err(SshAnswerError::Failed(why)) => {
                self.failed = Some(why.into());
                cx.notify();
            }
            result => {
                // Answered by its own button or key, it is the dialog on top,
                // wherever in it the keyboard is.
                self.close_now(window, cx);
                asks.update(cx, |asks, cx| asks.forget(id, cx));
                if matches!(result, Ok(SshAnswered::ConnectAgain)) && !cancelled {
                    super::again(profile, cx);
                }
            }
        }
    }

    /// Sends what was typed. Nothing is saved here: with the box ticked the
    /// answer asks to keep it, once the sign-in it is for has succeeded
    /// (the parent's `accept`).
    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.armed {
            return;
        }
        let typed: Vec<String> = self.fields.iter().map(|(f, _)| f.read(cx).value().to_string()).collect();
        let keep = match &self.waiting.question {
            SshQuestion::Passphrase { save_hop, .. } | SshQuestion::Password { save_hop, .. } => {
                // Jnana's own question has nothing to send while empty.
                if typed.iter().all(String::is_empty) {
                    return;
                }
                save_hop.is_some() && self.save
            }
            _ => false,
        };
        let typed: Vec<SshSecret> = typed.into_iter().map(SshSecret::new).collect();
        self.answer(if keep { SshAnswer::Keep(typed) } else { SshAnswer::Texts(typed) }, window, cx);
    }

    /// The words of the box: where the secret will go.
    fn keeps_words(&self, cx: &App) -> &'static str {
        let server = self.waiting.question.server();
        let Some(profile) = ProfileStore::global(cx).read(cx).profile(self.waiting.profile) else {
            return "Keep it, and save it with the connection";
        };
        // A saved connection's own hop goes to the keychain; a server it
        // only reaches by the way has nothing more to be saved with.
        let own = profile.ssh.as_ref().is_some_and(|ssh| ssh.hops().get(server.hop).is_some_and(|hop| hop.host == server.host && hop.port == server.port));
        if own { "Save in the keychain" } else { "Keep it" }
    }

    /// Ignores every answer until no key has come for a moment, so that what
    /// the person was typing never answers; then gives the field the keyboard.
    fn arm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.deadline = cx.background_executor().now() + HEEDS_AFTER;
        cx.spawn_in(window, async move |this, cx| {
            loop {
                let Ok(wait) = this.update(cx, |this, cx| this.deadline.saturating_duration_since(cx.background_executor().now())) else { return };
                if wait.is_zero() {
                    break;
                }
                cx.background_executor().timer(wait).await;
            }
            _ = this.update_in(cx, |this, window, cx| {
                this.armed = true;
                if let Some((first, _)) = this.fields.first() {
                    first.read(cx).focus_handle(cx).focus(window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn input(&self, at: usize, named: &str) -> AnyElement {
        match self.fields.get(at) {
            Some((field, hidden)) => Input::new(field)
                .id(SharedString::from(format!("ssh-answer-{at}")))
                .aria_label(named.to_string())
                // An eye only where there is something to show.
                .when(*hidden, |input| input.mask_toggle())
                .into_any_element(),
            None => v_flex().into_any_element(),
        }
    }

    fn card(&self, cx: &mut Context<Self>) -> ActionCard {
        let dialog = |title: String| ActionCard::dialog("ssh-card", title);
        let card = match &self.waiting.question {
            SshQuestion::NewServer { server, key_type, fingerprint, known_hosts } => {
                let facts = FactList::new("ssh-facts")
                    .fact("Server", format!("{}, port {}", server.host, server.port))
                    .fact("Reached", server.reached.clone())
                    .fact("Key", key_type.clone());
                dialog(format!("Do you trust {}?", server.named()))
                    .line("Jnana connects to this SSH server for the first time.")
                    .line(ID_CARD)
                    .shows(facts)
                    .shows(CopyLine::new("ssh-key", fingerprint.clone()).what("fingerprint"))
                    .shows(Caption::new("ssh-check", CHECK))
                    // Empty: nothing is written (UserKnownHostsFile none).
                    .when(!known_hosts.as_os_str().is_empty(), |card| {
                        card.shows(Caption::new("ssh-where", format!("Trust and remember adds the key to {}, as ssh does.", tilde(known_hosts))))
                    })
                    .shows(Caption::new("ssh-once", "Connect once lasts until you quit Jnana."))
                    .quiet("Cancel")
                    .other("Connect once")
                    .on_other(cx.listener(|this, _, window, cx| this.answer(SshAnswer::Once, window, cx)))
                    .primary("Trust and remember")
                    .on_primary(cx.listener(|this, _, window, cx| this.answer(SshAnswer::Trust, window, cx)))
            }
            SshQuestion::Program { server, command, file, line, before, .. } => {
                let from = format!("{}, line {line}", tilde(file));
                let shown = |id: &'static str, from: String, text: String| {
                    v_flex()
                        .w_full()
                        .gap_1()
                        .child(Caption::new(SharedString::from(format!("{id}-from")), from))
                        .child(ExactText::new(SharedString::from(format!("{id}-command")), text))
                };
                let card = match before {
                    None => dialog(format!("Run this program to reach {}?", server.host))
                        .line(format!(
                            "Your SSH settings say that a program on this computer opens the way to this server. Jnana runs this program each time it connects to {}.",
                            server.host
                        ))
                        .line("Allow it if you, or someone you trust, put it there.")
                        .shows(shown("ssh-now", format!("From {from}"), command.clone()))
                        .quiet("Not now")
                        .primary("Allow for this host"),
                    Some(before) => dialog(format!("The program for {} has changed", server.host))
                        .line("You allowed another command for this server. Jnana runs the new one only if you allow it too.")
                        .shows(shown("ssh-now", format!("Now, in {from}"), command.clone()))
                        .shows(shown("ssh-before", "Allowed before".to_string(), before.clone()))
                        .quiet("Not now")
                        .primary("Allow the new one"),
                };
                card.on_primary(cx.listener(|this, _, window, cx| this.answer(SshAnswer::Allow, window, cx)))
            }
            SshQuestion::ServerAsks { server, name, instructions, prompts, again } => {
                let mut ask = ServerAsk::new("ssh-ask", server.host.clone());
                let says = [name.as_str(), instructions.as_str()].into_iter().filter(|s| !s.trim().is_empty()).collect::<Vec<_>>().join("\n\n");
                if !says.is_empty() {
                    ask = ask.says(says);
                }
                if *again {
                    ask = ask.again(ASKED_AGAIN);
                }
                for (at, prompt) in prompts.iter().enumerate() {
                    ask = ask.question(prompt.text.clone(), self.input(at, &prompt.text));
                }
                ask = ask.note("Never type your computer’s password here.");
                dialog(format!("Sign in to {}", server.named())).line(WHOSE).field(ask).quiet("Cancel").primary("Sign in")
            }
            SshQuestion::Passphrase { key_file, save_hop, again, .. } => {
                let mut card = dialog("Unlock your SSH key".into())
                    .line(format!("The key {} is protected by a passphrase. It stays on this computer; the server never sees it.", tilde(key_file)));
                if *again {
                    card = card.line("That passphrase didn’t open the key.");
                }
                card.field(self.own_field("Passphrase".into(), save_hop.is_some(), cx)).quiet("Cancel").primary("Unlock")
            }
            SshQuestion::Password { server, user, save_hop, again } => {
                // Asked over a saved one: that one was left out, having
                // failed ("Enter password…").
                let saved = ProfileStore::global(cx).read(cx).profile(self.waiting.profile).and_then(|p| p.ssh.as_ref()).is_some_and(|ssh| {
                    ssh.hops().get(server.hop).is_some_and(|hop| {
                        hop.host == server.host && hop.port == server.port && matches!(hop.auth, SshAuth::Password) && !hop.secret.is_empty()
                    })
                });
                let why = if saved {
                    format!("The SSH password saved for {user} on this server didn’t sign in.")
                } else {
                    format!("Jnana has no SSH password saved for {user} on this server.")
                };
                let mut card = dialog(format!("Sign in to {}", server.named())).line(why);
                if *again {
                    card = card.line("The server didn’t take that password.");
                }
                card.field(self.own_field(format!("SSH password for {user}"), save_hop.is_some(), cx)).quiet("Cancel").primary("Sign in")
            }
        };
        let card = match &self.failed {
            Some(why) => card.line(why.clone()),
            None => card,
        };
        let card = card.on_quiet(cx.listener(|this, _, window, cx| this.answer(SshAnswer::Cancel, window, cx)));
        if self.fields.is_empty() { card } else { card.on_primary(cx.listener(|this, _, window, cx| this.send(window, cx))) }
    }

    /// Jnana's own question: its field and the offer to save.
    fn own_field(&self, label: String, can_save: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let words = self.keeps_words(cx);
        let save = can_save.then(|| {
            Checkbox::new("ssh-save").label(words).checked(self.save).on_change(cx.listener(|this, on: &bool, _, cx| {
                this.save = *on;
                cx.notify();
            }))
        });
        v_flex().w_full().gap_2().child(FormField::new(label.clone()).child(self.input(0, &label))).children(save)
    }
}

impl Render for SshCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Until it answers, the card itself holds the keyboard, so that what
        // is typed goes nowhere; with no field, its Cancel takes it.
        if !std::mem::replace(&mut self.focused, true) && !self.fields.is_empty() {
            let handle = self.focus.clone();
            cx.defer_in(window, move |_, window, cx| handle.focus(window, cx));
        }
        if self.dead && self.focus.contains_focused(window, cx) {
            self.dead = false;
            cx.defer_in(window, |this, window, cx| this.close(window, cx));
        }
        div().track_focus(&self.focus).child(self.card(cx))
    }
}
