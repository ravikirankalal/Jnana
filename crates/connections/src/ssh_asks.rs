//! What SSH tunnels ask the person, on the window's thread: the questions
//! that wait (`jnana_db`'s desk, followed), answering one, the words of the
//! places that wait, and which card may open now, never two.
//!
//! Children: `card.rs` draws the card, `refusal.rs` a changed key.
//!
//! Not here: what an answer does or when something is asked (`jnana_db`), or
//! where the waiting places stand (the header, rows, strips and palette).

pub mod card;
pub mod refusal;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui_kit::component::WindowExt as _;
use gpui_kit::{AnyWindowHandle, App, AppContext as _, Context, Entity, Global, InputPreference, Window};
use jnana_db::{SshAnswer, SshAnswerError, SshAnswered, SshChangedKey, SshQuestion, SshTunnel, SshWaiting, SshWorked};
use uuid::Uuid;

use crate::{Asked, ConnectionRegistry, ProfileStore};

type Answer = Rc<dyn Fn(u64, SshAnswer) -> Result<SshAnswered, SshAnswerError>>;
type Dismiss = Rc<dyn Fn(u64)>;

pub struct SshAsks {
    waiting: Vec<SshWaiting>,
    /// The question whose card is open.
    open: Option<u64>,
    answer: Answer,
    dismiss: Dismiss,
    changed: Changed,
    /// Questions whose card didn't open over what the person was typing.
    held: HashSet<u64>,
    /// The last press for a connect of each connection.
    presses: HashMap<Uuid, Press>,
    /// Secrets that signed in and have no saved hop yet: kept until the
    /// connection they are for is saved or its form is closed.
    unsaved: Vec<SshWorked>,
    /// How many connection forms are open: each may save its copy again.
    forms: usize,
}

/// One press of Connect, Reconnect, Test or Try again.
struct Press {
    /// Where it was pressed.
    window: Option<AnyWindowHandle>,
    /// Whether a key has gone into a text field since, outside a dialog.
    typed: bool,
}

type Changed = Rc<dyn Fn(Uuid) -> Option<SshChangedKey>>;

struct GlobalAsks(Entity<SshAsks>);

impl Global for GlobalAsks {}

pub(crate) fn install(cx: &mut App) -> Entity<SshAsks> {
    let asks = cx.new(|_| SshAsks {
        waiting: Vec::new(),
        open: None,
        answer: Rc::new(|id, answer| jnana_db::answer_ssh(id, answer)),
        dismiss: Rc::new(|id| jnana_db::dismiss_ssh(id)),
        changed: Rc::new(|profile| jnana_db::ssh_changed_key(profile)),
        held: HashSet::new(),
        presses: HashMap::new(),
        unsaved: Vec::new(),
        forms: 0,
    });
    cx.set_global(GlobalAsks(asks.clone()));
    let typed = asks.clone();
    cx.observe_keystrokes(move |event, window, cx| {
        // A shortcut isn't typing; pasting is.
        let modifiers = event.keystroke.modifiers;
        let shortcut = (modifiers.control || modifiers.platform)
            && event.keystroke.key != "v"
            && !matches!(event.input_preference, InputPreference::CharacterInput);
        if shortcut || typed.read(cx).presses.values().all(|press| press.typed) {
            return;
        }
        // Keys in a dialog are for what the dialog asks (the connection form
        // that started the connect, a card).
        if !window.has_active_dialog(cx) && window.focused_input(cx).is_some() {
            typed.update(cx, |asks, _| asks.presses.values_mut().for_each(|press| press.typed = true));
        }
    })
    .detach();
    // A headless test says what waits by hand: the desk is one for the whole
    // process, and so for every test in it.
    if !cx.is_test() {
        follow_desk(&asks, cx);
    }
    asks
}

/// Follows what `jnana_db`'s desk has waiting, and keeps what signed in.
fn follow_desk(asks: &Entity<SshAsks>, cx: &mut App) {
    asks.update(cx, |_, cx| {
        let mut changes = jnana_db::ssh_waiting_changes();
        cx.spawn(async move |this, cx| {
            loop {
                if this.update(cx, |this, cx| this.follow(jnana_db::ssh_waiting(), cx)).is_err() {
                    return;
                }
                // Outside the update: saving a profile asks here what waits
                // for it.
                let worked = jnana_db::take_ssh_worked();
                if !worked.is_empty() {
                    cx.update(|cx| accept(worked, cx));
                }
                if changes.changed().await.is_err() {
                    return;
                }
            }
        })
        .detach();
    });
}

impl SshAsks {
    pub fn global(cx: &App) -> Entity<Self> {
        cx.global::<GlobalAsks>().0.clone()
    }

    pub fn try_global(cx: &App) -> Option<Entity<Self>> {
        cx.try_global::<GlobalAsks>().map(|g| g.0.clone())
    }

    /// For a headless test that signs in to a stand-in SSH host: the real
    /// desk is followed, as outside tests.
    #[cfg(any(test, feature = "test-support"))]
    pub fn follow_desk_for_test(cx: &mut App) {
        follow_desk(&Self::global(cx), cx);
    }

    fn follow(&mut self, waiting: Vec<SshWaiting>, cx: &mut Context<Self>) {
        if self.waiting != waiting {
            self.waiting = waiting;
            cx.notify();
        }
    }

    /// Whether question `id`'s card stayed shut because the person was
    /// typing.
    pub fn held(&self, id: u64) -> bool {
        self.held.contains(&id)
    }

    /// Whether a card is up: what only the person may answer.
    pub fn card_is_open(&self) -> bool {
        self.open.is_some()
    }

    /// A connection form opened.
    pub(crate) fn form_opened(&mut self) {
        self.forms += 1;
    }

    /// The form of connection `profile` closed: what it hadn't saved goes.
    pub(crate) fn form_closed(&mut self, profile: Uuid) {
        self.forms = self.forms.saturating_sub(1);
        self.forget_unsaved(profile);
    }

    /// Connection `profile` was saved: with no form left to save it again,
    /// nothing more is kept for it.
    pub(crate) fn saved(&mut self, profile: Uuid) {
        if self.forms == 0 {
            self.forget_unsaved(profile);
        }
    }

    fn forget_unsaved(&mut self, profile: Uuid) {
        self.unsaved.retain(|w| w.profile != profile);
    }

    /// Puts into `ssh`, connection `profile`'s, the secrets that signed in
    /// before it had a hop to keep them; never over one it has. Kept while a
    /// form is open: it saves its own copy more than once. Whether any went
    /// in.
    pub(crate) fn hand_over(&self, profile: Uuid, ssh: &mut SshTunnel) -> bool {
        let mut went = false;
        for worked in self.unsaved.iter().filter(|w| w.profile == profile) {
            let free = ssh.hops().get(worked.hop).is_some_and(|hop| hop.secret.is_empty());
            went |= free && jnana_db::keep_ssh_secret(ssh, worked);
        }
        went
    }

    /// Every question that waits, oldest first.
    pub fn waiting(&self) -> &[SshWaiting] {
        &self.waiting
    }

    pub fn get(&self, id: u64) -> Option<&SshWaiting> {
        self.waiting.iter().find(|w| w.id == id)
    }

    /// What connection `profile` waits for.
    pub fn of_profile(&self, profile: Uuid) -> Option<&SshWaiting> {
        self.waiting.iter().find(|w| w.profile == profile)
    }

    /// Headless tests: what waits, and what answering and dismissing do.
    #[doc(hidden)]
    pub fn stand_in(&mut self, waiting: Vec<SshWaiting>, answer: Answer, dismiss: Dismiss, cx: &mut Context<Self>) {
        self.answer = answer;
        self.dismiss = dismiss;
        self.follow(waiting, cx);
    }

    /// The changed key the last connect of `profile` met, if it met one.
    pub fn changed_key(&self, profile: Uuid) -> Option<SshChangedKey> {
        (self.changed)(profile)
    }

    /// Headless tests: which connection met a changed key.
    #[doc(hidden)]
    pub fn stand_in_changed(&mut self, changed: Changed, cx: &mut Context<Self>) {
        self.changed = changed;
        cx.notify();
    }

    /// Takes `id` off the list at once; the desk says the same soon.
    fn forget(&mut self, id: u64, cx: &mut Context<Self>) {
        self.waiting.retain(|w| w.id != id);
        cx.notify();
    }
}

/// Keeps each secret that has signed in: in the saved connection's hop with
/// that host, port and user; with no such hop, until the connection is saved.
/// What no sign-in took never comes here.
pub fn accept(worked: Vec<SshWorked>, cx: &mut App) {
    for worked in worked {
        let store = ProfileStore::global(cx);
        let saved = store.read(cx).profile(worked.profile).cloned();
        let kept = saved.and_then(|mut p| jnana_db::keep_ssh_secret(p.ssh.as_mut()?, &worked).then_some(p));
        match kept {
            Some(p) => store.update(cx, |s, cx| s.save(p, cx)),
            None => SshAsks::global(cx).update(cx, |asks, cx| {
                asks.unsaved.retain(|w| (w.profile, w.hop) != (worked.profile, worked.hop));
                asks.unsaved.push(worked);
                cx.notify();
            }),
        }
    }
}

/// Notes that the person just pressed for a connect of `profile` here: its
/// card comes up in this window, unless they type before it can.
pub(crate) fn pressed(profile: Uuid, cx: &mut App) {
    let Some(asks) = SshAsks::try_global(cx) else { return };
    let window = cx.active_window();
    // After the key that pressed, if a key did (Return in the palette, a
    // shortcut): its observers run before what is deferred, so it isn't
    // taken for typing.
    cx.defer(move |cx| {
        asks.update(cx, |asks, _| {
            asks.presses.insert(profile, Press { window, typed: false });
        });
    });
}

/// The words of the button where a question waits.
pub fn button_words(waiting: &SshWaiting) -> &'static str {
    if waiting.stopped {
        "Try again"
    } else if matches!(waiting.question, SshQuestion::Program { .. }) {
        "Look at it…"
    } else {
        "Answer…"
    }
}

/// The line of a row in a list of connections.
pub fn row_words(waiting: &SshWaiting) -> String {
    match &waiting.question {
        SshQuestion::NewServer { server, .. } if !waiting.stopped => format!("{} is new: do you trust it?", server.named()),
        _ => waiting.words(),
    }
}

/// The sentence of the strip over a tab; `lost`: its session was lost.
pub fn strip_words(waiting: &SshWaiting, lost: bool, held: bool) -> String {
    let words = waiting.words();
    if held && !waiting.stopped {
        format!("Not connected: {words}. It didn’t open over what you were typing.")
    } else if waiting.stopped {
        format!("Not connected: {words}.")
    } else if lost {
        format!("The connection was lost. To reconnect, {words}.")
    } else {
        format!("Not connected: {words}, and waits for your answer.")
    }
}

/// Connects again for the person, who has answered or wants to be asked.
fn again(profile: Uuid, cx: &mut App) {
    ConnectionRegistry::global(cx).update(cx, |c, cx| c.reconnect(profile, Asked::ByPerson, cx));
}

/// The button where question `id` waits: its card, or, where nothing holds
/// the server open for what would be typed, a connect that asks afresh.
pub fn act(id: u64, window: &mut Window, cx: &mut App) {
    let asks = SshAsks::global(cx);
    let Some(waiting) = asks.read(cx).get(id).cloned() else { return };
    let kept = matches!(waiting.question, SshQuestion::NewServer { .. } | SshQuestion::Program { .. });
    if !waiting.stopped && (waiting.live || kept) {
        card::open(id, window, cx);
    } else {
        let dismiss = asks.read(cx).dismiss.clone();
        dismiss(id);
        asks.update(cx, |asks, cx| asks.forget(id, cx));
        again(waiting.profile, cx);
    }
}

/// Opens the card of a question a connect is holding a server open for, when
/// none is open: what a person just pressed for. A question nobody pressed
/// for never opens by itself.
///
/// It opens in the window the person pressed in. What decides is typing, not
/// focus: when a key has gone into a text field outside a dialog since the
/// press, the question waits where it is shown ("Answer…") and never opens by
/// itself after.
pub fn attend(window: &mut Window, cx: &mut App) {
    open_next(true, window, cx);
}

/// The next card after one the person has just answered: they are at it, so
/// what they typed before doesn't count.
pub(crate) fn after_card(window: &mut Window, cx: &mut App) {
    open_next(false, window, cx);
}

fn open_next(heed_typing: bool, window: &mut Window, cx: &mut App) {
    let Some(asks) = SshAsks::try_global(cx) else { return };
    let here = window.window_handle();
    let open_windows = cx.windows();
    let next = {
        let asks = asks.read(cx);
        if asks.open.is_some() {
            return;
        }
        asks.waiting
            .iter()
            .filter(|w| w.live && !w.stopped && !asks.held.contains(&w.id))
            // The window pressed in, unless it has been closed since.
            .find(|w| {
                let pressed_in = asks.presses.get(&w.profile).and_then(|press| press.window);
                pressed_in.is_none_or(|pressed| pressed == here || !open_windows.contains(&pressed))
            })
            .map(|w| (w.id, asks.presses.get(&w.profile).is_some_and(|press| press.typed)))
    };
    let Some((id, typed)) = next else { return };
    if heed_typing && typed {
        asks.update(cx, |asks, cx| {
            asks.held.insert(id);
            cx.notify();
        });
        return;
    }
    card::open(id, window, cx);
}
