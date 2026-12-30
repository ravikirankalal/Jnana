//! The card of one SSH question, in a dialog (boards `ssh-new-server`,
//! `ssh-server-asks`, `ssh-program`): what is asked, what the answer rests
//! on, the buttons. Cancel has the keyboard where the answer agrees to
//! something, so ↵ never agrees; where something is typed the field has it
//! and ↵ sends. What is typed lives in the card and goes with it.
//!
//! Not here: the components (`jnana_ui::system`), when a card opens (the
//! parent), or what an answer does (`jnana_db`).

use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{WindowExt as _, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, Focusable as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, rems,
};
use jnana_db::{SshAnswer, SshAnswerError, SshAnswered, SshQuestion, SshSecret, SshWaiting};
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
    fields: Vec<Entity<InputState>>,
    save: bool,
    /// Why what was agreed to couldn't be kept.
    failed: Option<SharedString>,
    focused: bool,
    _subscriptions: Vec<Subscription>,
}

/// Opens the card of question `id`, unless one is open.
pub(super) fn open(id: u64, window: &mut Window, cx: &mut App) {
    let asks = SshAsks::global(cx);
    if asks.read(cx).open.is_some() {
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
        let fields: Vec<Entity<InputState>> = hidden.iter().map(|hidden| cx.new(|cx| InputState::new(window, cx).masked(*hidden))).collect();
        let mut subscriptions: Vec<Subscription> = fields
            .iter()
            .map(|field| {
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
        Self { waiting, fields, save: true, failed: None, focused: false, _subscriptions: subscriptions }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        SshAsks::global(cx).update(cx, |asks, _| asks.open = None);
        window.close_dialog(cx);
        // The next one, once this card is off the screen.
        window.defer(cx, super::attend);
    }

    fn answer(&mut self, answer: SshAnswer, window: &mut Window, cx: &mut Context<Self>) {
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
                self.close(window, cx);
                asks.update(cx, |asks, cx| asks.forget(id, cx));
                if matches!(result, Ok(SshAnswered::ConnectAgain)) && !cancelled {
                    super::again(profile, cx);
                }
            }
        }
    }

    /// Sends what was typed, keeping it as the hop's secret when asked to.
    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed: Vec<String> = self.fields.iter().map(|f| f.read(cx).value().to_string()).collect();
        let own = match &self.waiting.question {
            SshQuestion::Passphrase { save_hop, .. } | SshQuestion::Password { save_hop, .. } => {
                // Jnana's own question has nothing to send while empty.
                if typed.iter().all(String::is_empty) {
                    return;
                }
                *save_hop
            }
            _ => None,
        };
        if let Some(hop) = own.filter(|_| self.save)
            && let Some(secret) = typed.first()
        {
            keep_secret(self.waiting.profile, hop, secret, cx);
        }
        let answer = SshAnswer::Texts(typed.into_iter().map(SshSecret::new).collect());
        self.answer(answer, window, cx);
    }

    fn input(&self, at: usize, named: &str) -> AnyElement {
        match self.fields.get(at) {
            Some(field) => Input::new(field).id(SharedString::from(format!("ssh-answer-{at}"))).aria_label(named.to_string()).mask_toggle().into_any_element(),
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
                dialog(format!("Do you trust {}?", server.host))
                    .line("Jnana connects to this SSH server for the first time.")
                    .line(ID_CARD)
                    .shows(facts)
                    .shows(CopyLine::new("ssh-key", fingerprint.clone()).what("fingerprint"))
                    .shows(Caption::new("ssh-check", CHECK))
                    .shows(Caption::new("ssh-where", format!("Trust and remember adds the key to {}, as ssh does.", tilde(known_hosts))))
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
                dialog(format!("Sign in to {}", server.host)).line(WHOSE).field(ask).quiet("Cancel").primary("Sign in")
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
                let mut card = dialog(format!("Sign in to {}", server.host)).line(format!("Jnana has no SSH password saved for {user} on this server."));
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
        let save = can_save.then(|| {
            Checkbox::new("ssh-save").label("Save in the keychain").checked(self.save).on_change(cx.listener(|this, on: &bool, _, cx| {
                this.save = *on;
                cx.notify();
            }))
        });
        v_flex().w_full().gap_2().child(FormField::new(label.clone()).child(self.input(0, &label))).children(save)
    }
}

/// Keeps `secret` as hop `hop`'s of the saved connection `profile`. A code a
/// server asks for never comes here.
fn keep_secret(profile: uuid::Uuid, hop: usize, secret: &str, cx: &mut App) {
    let store = ProfileStore::global(cx);
    let Some(mut p) = store.read(cx).profile(profile).cloned() else { return };
    let Some(ssh) = p.ssh.as_mut() else { return };
    match ssh.jumps.get_mut(hop) {
        Some(jump) => jump.secret = secret.to_string(),
        None if hop == ssh.jumps.len() => ssh.secret = secret.to_string(),
        None => return,
    }
    store.update(cx, |s, cx| s.save(p, cx));
}

impl Render for SshCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Something to type: its field has the keyboard. Else the card gives
        // it to Cancel itself.
        if !std::mem::replace(&mut self.focused, true)
            && let Some(first) = self.fields.first()
        {
            let handle = first.read(cx).focus_handle(cx);
            cx.defer_in(window, move |_, window, cx| handle.focus(window, cx));
        }
        self.card(cx)
    }
}
