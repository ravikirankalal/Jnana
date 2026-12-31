//! Asks for the password of a connection that keeps none (phase 11f, QA
//! #1): Ask each time, or a found connection whose place had no password.
//! Opening it asks first; the connection tab opens once there is one.

use gpui_kit::component::{
    ActiveTheme as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _,
    Subscription, Window, div, prelude::FluentBuilder as _, rems,
};
use jnana_db::{PasswordSource, SshAuth};
use jnana_ui::system::{Answers, DialogWords};
use uuid::Uuid;

use crate::{ConnectionRegistry, ProfileStore};

/// Whether opening connection `id` needs a password first: it has no
/// session open, keeps no password, and either asks each time or its
/// sign-in said "Needs a password" (kept in the keychain, but nothing is
/// there). The same test the rows use for "Needs a password".
pub fn needs_password(id: Uuid, cx: &App) -> bool {
    let Some(p) = ProfileStore::global(cx).read(cx).profile(id) else { return false };
    if !p.password.is_empty() {
        return false;
    }
    let says_so = crate::Discovery::try_global(cx).is_some_and(|d| {
        matches!(d.read(cx).sign_in(id), jnana_db::found::SignIn::NoPassword | jnana_db::found::SignIn::Refused { .. })
    });
    if p.password_source != PasswordSource::AskEachTime && !says_so {
        return false;
    }
    !matches!(ConnectionRegistry::global(cx).read(cx).status(id), crate::ConnStatus::Connected | crate::ConnStatus::Connecting)
}

/// Enter password…: wherever a row says "Needs a password" or "Password
/// refused". Asks for it (the field focused), then opens the connection
/// with what was typed.
pub fn enter_password(id: Uuid, window: &mut Window, cx: &mut App) {
    ask_password(id, window, cx, move |window, cx| crate::doors::open_connection(id, window, cx));
}

/// [`enter_password`], and `closed` when the prompt goes away without a
/// password taken (Cancel, Esc, the dialog dismissed): a terminal's
/// Connect forgets its choice then.
pub fn enter_password_or(id: Uuid, window: &mut Window, cx: &mut App, closed: impl FnOnce(&mut App) + 'static) {
    ask(id, window, cx, Box::new(move |window, cx| crate::doors::open_connection(id, window, cx)), Some(Box::new(closed)));
}

/// Whether what refused connection `id` was its SSH tunnel, not the
/// database: then there is no database password to ask for, and connecting
/// again asks the tunnel's own question.
pub fn refused_by_tunnel(id: Uuid, cx: &App) -> bool {
    let registry = ConnectionRegistry::global(cx).read(cx);
    if registry.failed_by(id) != jnana_db::Speaker::Ssh {
        return false;
    }
    let crate::ConnStatus::Failed(error) = registry.status(id) else { return false };
    // Of what the tunnel says, what a secret answers.
    ["refused the sign-in", "asks for more than Jnana", "passphrase for the key"].iter().any(|words| error.contains(words))
}

/// What "Enter password…" leads to after the tunnel refused.
enum SshWay {
    /// The saved password or passphrase of this hop was refused: connect
    /// without it, so the SSH card asks.
    Ask(usize),
    /// Nothing typed would help (a key the server refused): the SSH settings.
    Settings,
    /// Nothing saved was the refused one: connecting asks what it needs.
    Connect,
    /// Which hop refused isn't known: connect with nothing left out and no
    /// refusal lifted, so nothing refused is sent.
    Unknown,
}

fn ssh_way(id: Uuid, cx: &App) -> SshWay {
    let registry = ConnectionRegistry::global(cx).read(cx);
    let crate::ConnStatus::Failed(error) = registry.status(id) else { return SshWay::Connect };
    if jnana_ui::status::no_password_mends(&error) {
        return SshWay::Settings;
    }
    let Some(ssh) = ProfileStore::global(cx).read(cx).profile(id).and_then(|p| p.ssh.clone()) else { return SshWay::Connect };
    // A server the SSH config adds on the way has no secret saved here.
    if jnana_db::ssh_own_words(&error).contains("Through ") {
        return SshWay::Unknown;
    }
    let Some(hop) = registry.failed_hop(id) else { return SshWay::Unknown };
    let Some(auth) = ssh.hops().get(hop).map(|h| h.auth.clone()) else { return SshWay::Unknown };
    let refused = match (jnana_db::ssh_reason(&error), auth) {
        ("Password refused" | "Password or code refused" | "Password expired", SshAuth::Password) => true,
        ("Wrong passphrase", SshAuth::KeyFile(_)) => true,
        _ => false,
    };
    if refused { SshWay::Ask(hop) } else { SshWay::Connect }
}

/// Whether only the person can open connection `id` now: its password is
/// theirs to give, or its SSH tunnel refused one. What opens a connection for
/// an agent asks this first and, if so, says it waits for them: it never
/// reaches [`ask_password`] or [`enter_password`], which connect as the
/// person's own press.
pub fn waits_for_the_user(id: Uuid, cx: &App) -> bool {
    needs_password(id, cx) || refused_by_tunnel(id, cx)
}

type Then = Box<dyn FnOnce(&mut Window, &mut App)>;

struct PasswordPrompt {
    id: Uuid,
    password: Entity<InputState>,
    save: bool,
    /// Connect with nothing typed: say so, and stay open.
    empty: bool,
    /// Focus goes to the field on the first frame (the dialog takes it as
    /// it opens).
    focused: bool,
    then: Option<Then>,
    _subscription: Subscription,
}

impl PasswordPrompt {
    fn done(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self.password.read(cx).value().to_string();
        if typed.is_empty() {
            self.empty = true;
            let handle = self.password.read(cx).focus_handle(cx);
            handle.focus(window, cx);
            cx.notify();
            return;
        }
        let store = ProfileStore::global(cx);
        if let Some(mut p) = store.read(cx).profile(self.id).cloned() {
            // Typed by the person: sent, even if the same was just refused.
            jnana_db::send_again(&jnana_db::ConnectionProfile { password: typed.clone(), ..p.clone() });
            if self.save {
                // Saved (the default): used from now on, after a restart too.
                p.password = typed;
                p.password_source = PasswordSource::Keychain;
                store.update(cx, |s, cx| s.save(p, cx));
            } else {
                // Unticked: this run only, never written.
                let id = self.id;
                store.update(cx, |s, cx| s.use_password_this_session(id, typed, cx));
            }
        }
        window.close_dialog(cx);
        if let Some(then) = self.then.take() {
            then(window, cx);
        }
    }
}

impl Render for PasswordPrompt {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !std::mem::replace(&mut self.focused, true) {
            let handle = self.password.read(cx).focus_handle(cx);
            cx.defer_in(window, move |_, window, cx| handle.focus(window, cx));
        }
        let theme = cx.theme();
        let (muted, danger) = (theme.muted_foreground, theme.danger);
        let empty = self.empty;
        v_flex()
            .gap_3()
            .child(
                v_flex()
                    .gap_1()
                    .child(Input::new(&self.password).id("ask-password").aria_label("Password").mask_toggle())
                    .when(empty, |d| d.child(div().id("ask-password-empty").text_xs().text_color(danger).child("Type the password, or Cancel."))),
            )
            .child(
                v_flex()
                    .gap_1()
                    .child(
                        Checkbox::new("ask-password-save")
                            .label("Save in the keychain")
                            .checked(self.save)
                            .on_change(cx.listener(|this, on: &bool, _, cx| {
                                this.save = *on;
                                cx.notify();
                            })),
                    )
                    .child(div().pl(rems(1.375)).text_xs().text_color(muted).child("Otherwise Jnana asks again after it quits.")),
            )
    }
}

/// Asks for connection `id`'s password, then runs `then` (which opens it).
pub fn ask_password(id: Uuid, window: &mut Window, cx: &mut App, then: impl FnOnce(&mut Window, &mut App) + 'static) {
    ask(id, window, cx, Box::new(then), None);
}

fn ask(id: Uuid, window: &mut Window, cx: &mut App, then: Then, closed: Option<Box<dyn FnOnce(&mut App)>>) {
    let Some(p) = ProfileStore::global(cx).read(cx).profile(id).cloned() else { return };
    ProfileStore::global(cx).update(cx, |s, cx| s.take_up(id, cx));
    if refused_by_tunnel(id, cx) {
        match ssh_way(id, cx) {
            // No box that couldn't help, and nothing is sent.
            SshWay::Settings => {
                crate::open_connection_dialog(crate::Mode::Edit(id, Some(crate::Section::Ssh)), window, cx);
                if let Some(closed) = closed {
                    closed(cx);
                }
                return;
            }
            // Connecting from here, so that `then` finds it under way and
            // doesn't come back to ask.
            SshWay::Ask(hop) => ConnectionRegistry::global(cx).update(cx, |c, cx| c.connect_asking(id, hop, cx)),
            SshWay::Connect => ConnectionRegistry::global(cx).update(cx, |c, cx| c.connect(id, crate::Asked::ByPerson, cx)),
            SshWay::Unknown => ConnectionRegistry::global(cx).update(cx, |c, cx| c.connect(id, crate::Asked::ByRun, cx)),
        }
        // Later: the press may come from inside the window shell's own
        // update, which `then` goes back into.
        window.defer(cx, then);
        return;
    }
    let title: SharedString = format!("Sign in to {}", p.display_name()).into();
    let user = if p.user.is_empty() { p.engine.default_user().to_string() } else { p.user.clone() };
    let subtitle: SharedString = format!("Password for {user} on {}", if p.host.is_empty() { "this computer".into() } else { p.host.clone() }).into();
    let view = cx.new(|cx| {
        let password = cx.new(|cx| InputState::new(window, cx).masked(true));
        let subscription = cx.subscribe_in(&password, window, |this: &mut PasswordPrompt, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => this.done(window, cx),
            InputEvent::Change if this.empty => {
                this.empty = false;
                cx.notify();
            }
            _ => {}
        });
        // A password entered once is kept (the user's rule): ticked unless
        // the user unticks it.
        // Gone without a password taken (`then` never ran): say so once.
        if let Some(closed) = closed {
            cx.on_release(move |this: &mut PasswordPrompt, cx| {
                if this.then.is_some() {
                    closed(cx);
                }
            })
            .detach();
        }
        PasswordPrompt { id, password, save: true, empty: false, focused: false, then: Some(then), _subscription: subscription }
    });
    let width = rems(28.).to_pixels(window.rem_size());
    window.open_dialog(cx, move |dialog, _, cx| {
        let muted = cx.theme().muted_foreground;
        let ok = view.clone();
        let enter = view.clone();
        dialog
            .w(width)
            // The dialog's own Enter: Connect, which closes only with a password.
            .on_ok(move |_, window, cx| {
                enter.update(cx, |this, cx| this.done(window, cx));
                false
            })
            .title(
                v_flex()
                    .gap_0p5()
                    .child(DialogWords::new("ask-password-title", title.clone()))
                    .child(div().text_sm().text_color(muted).child(DialogWords::new("ask-password-text", subtitle.clone()))),
            )
            .child(view.clone())
            .footer(Answers::new(
                h_flex()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .child(Button::new("ask-password-cancel").ghost().label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
                    .child(Button::new("ask-password-connect").primary().label("Connect").on_click(move |_, window, cx| {
                        ok.update(cx, |this, cx| this.done(window, cx));
                    })),
            ))
    });
}
