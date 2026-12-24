//! The table calls under way and stopping them: the user's Stop, the agent's
//! `stop`, and the strip over the tab that offers it.
//!
//! Not here: what each call does when told to stop (`edit`, `undo`, `end`).

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::{App, AsyncApp, Entity, Global, WeakEntity};
use jnana_query::{AgentOutcome, QueryTab};

use super::super::{ClientId, Hub};
use super::STRIP;
use super::state::me_and_session;

/// Each agent's table calls under way: `stop` raises their flags.
#[derive(Default)]
struct Stops(HashMap<ClientId, Vec<UnderWay>>);
impl Global for Stops {}

#[derive(Clone)]
pub(super) struct UnderWay {
    pub(super) flag: Rc<Cell<bool>>,
    session: String,
    tab: WeakEntity<QueryTab>,
    /// Its action in the tab's journal, once it has one.
    pub(super) action: Rc<Cell<Option<u32>>>,
    /// The stop was the user's.
    pub(super) by_user: Rc<Cell<bool>>,
    /// Its write is held for the user's Commit or Roll back.
    pub(super) held: Rc<Cell<bool>>,
}

/// Whether a call of `client`'s already holds a write for the user in `tab`.
pub(super) fn another_held(client: ClientId, tab: &Entity<QueryTab>, cx: &mut App) -> bool {
    let id = tab.entity_id();
    cx.default_global::<Stops>().0.get(&client).is_some_and(|calls| calls.iter().any(|c| c.held.get() && Rc::strong_count(&c.flag) > 1 && c.tab.entity_id() == id))
}

/// The strip over `tab` offers Stop while a call that waits or runs there can
/// be stopped.
pub(super) fn refresh_stop(tab: &Entity<QueryTab>, cx: &mut App) {
    let id = tab.entity_id();
    let live = cx.default_global::<Stops>().0.values().flatten().any(|c| Rc::strong_count(&c.flag) > 1 && c.tab.entity_id() == id);
    tab.update(cx, |t, cx| t.set_agent_stoppable(live, cx));
}

/// The user's Stop on the strip or in Activity: every agent's call under way
/// in `tab` is to stop, whatever it waits for or runs. False when none was.
pub fn user_stop(tab: &Entity<QueryTab>, cx: &mut App) -> bool {
    let id = tab.entity_id();
    let mut found = false;
    for call in cx.default_global::<Stops>().0.values().flatten() {
        if Rc::strong_count(&call.flag) > 1 && call.tab.entity_id() == id {
            call.by_user.set(true);
            call.flag.set(true);
            found = true;
        }
    }
    found
}

/// The agent's `stop`: `None` when it had no table call under way. They are
/// now to stop (the card goes, the wait ends, the statement is cancelled);
/// `Some(true)`: a statement of its runs beside the user's changes, which a
/// cancel would cost, so it is not cancelled.
pub(in crate::agents) fn stop(client: ClientId, cx: &mut App) -> Option<bool> {
    let calls = cx.default_global::<Stops>().0.remove(&client).unwrap_or_default();
    let mut found = None;
    for call in calls {
        // A flag only this list holds is a call that has ended.
        if Rc::strong_count(&call.flag) < 2 {
            continue;
        }
        call.flag.set(true);
        let beside = call.action.get().zip(call.tab.upgrade()).is_some_and(|(id, tab)| {
            let controls = tab.read(cx).results_controls().read(cx);
            controls.agent_outcome(id) == AgentOutcome::Sending && !controls.agent_owns_all(&call.session)
        });
        found = Some(found.unwrap_or(false) || beside);
    }
    found
}

pub(super) fn under_way(client: ClientId, tab: &Entity<QueryTab>, cx: &mut App) -> UnderWay {
    let session = me_and_session(client, cx).1;
    let call = UnderWay { flag: Rc::default(), session, tab: tab.downgrade(), action: Rc::default(), by_user: Rc::default(), held: Rc::default() };
    let mine = cx.default_global::<Stops>().0.entry(client).or_default();
    mine.retain(|c| Rc::strong_count(&c.flag) > 1);
    mine.push(call.clone());
    tab.update(cx, |t, cx| t.set_agent_stoppable(true, cx));
    call
}

/// The strip at rest after a table step.
pub(super) fn calm_strip_table(client: ClientId, tab: &Entity<QueryTab>, step: u32, cx: &mut AsyncApp) {
    cx.update(|cx| {
        let Some(agent) = Hub::global(cx).read(cx).agent_label(client) else { return };
        tab.update(cx, |f, cx| f.set_agent_strip(Some((&agent, Some(step), STRIP)), cx));
    });
}
