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

use std::rc::Rc;

use gpui_kit::{App, AppContext as _, Context, Entity, Global, Window};
use jnana_db::{SshAnswer, SshAnswerError, SshAnswered, SshChangedKey, SshQuestion, SshWaiting};
use uuid::Uuid;

use crate::{Asked, ConnectionRegistry};

type Answer = Rc<dyn Fn(u64, SshAnswer) -> Result<SshAnswered, SshAnswerError>>;
type Dismiss = Rc<dyn Fn(u64)>;

pub struct SshAsks {
    waiting: Vec<SshWaiting>,
    /// The question whose card is open.
    open: Option<u64>,
    answer: Answer,
    dismiss: Dismiss,
    changed: Changed,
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
    });
    cx.set_global(GlobalAsks(asks.clone()));
    // A headless test says what waits by hand: the desk is one for the whole
    // process, and so for every test in it.
    if !cx.is_test() {
        asks.update(cx, |_, cx| {
            let mut changes = jnana_db::ssh_waiting_changes();
            cx.spawn(async move |this, cx| {
                loop {
                    if this.update(cx, |this, cx| this.follow(jnana_db::ssh_waiting(), cx)).is_err() || changes.changed().await.is_err() {
                        return;
                    }
                }
            })
            .detach();
        });
    }
    asks
}

impl SshAsks {
    pub fn global(cx: &App) -> Entity<Self> {
        cx.global::<GlobalAsks>().0.clone()
    }

    pub fn try_global(cx: &App) -> Option<Entity<Self>> {
        cx.try_global::<GlobalAsks>().map(|g| g.0.clone())
    }

    fn follow(&mut self, waiting: Vec<SshWaiting>, cx: &mut Context<Self>) {
        if self.waiting != waiting {
            self.waiting = waiting;
            cx.notify();
        }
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
        SshQuestion::NewServer { server, .. } if !waiting.stopped => format!("{} is new: do you trust it?", server.host),
        _ => waiting.words(),
    }
}

/// The sentence of the strip over a tab; `lost`: its session was lost.
pub fn strip_words(waiting: &SshWaiting, lost: bool) -> String {
    let words = waiting.words();
    if waiting.stopped {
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
pub fn attend(window: &mut Window, cx: &mut App) {
    let Some(asks) = SshAsks::try_global(cx) else { return };
    let next = {
        let asks = asks.read(cx);
        if asks.open.is_some() {
            return;
        }
        asks.waiting.iter().find(|w| w.live && !w.stopped).map(|w| w.id)
    };
    if let Some(id) = next {
        card::open(id, window, cx);
    }
}
