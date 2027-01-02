//! Who did what to a tab or a connection, written down where it is done (a
//! card's answer, a close, a Connect), so that whoever reports it later
//! never has to guess.
//!
//! Not here: what changed (the parts themselves), statements run or stopped
//! (the Activity log), and telling an agent (the app's `agents`).

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Instant;

use gpui_kit::{App, Global};
use uuid::Uuid;

/// Acts kept; the oldest go.
const KEPT: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Subject {
    /// A tab, by its entity id.
    Tab(u64),
    Connection(Uuid),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Did {
    Closed,
    Renamed,
    Edited,
    Queried,
    /// A table tab followed a foreign key.
    Followed,
    /// A table tab went back or forward along the keys it followed.
    Stepped,
    Connected,
    Disconnected,
    /// A card or a question answered yes.
    Allowed,
    /// Answered no.
    Denied,
    /// A card or a question that went with no answer.
    Unanswered,
    /// The Commit bar's Commit or Roll back pressed.
    Ended,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Who {
    User,
    /// An agent, by its session's token.
    Agent(Arc<str>),
    Jnana,
}

#[derive(Clone, Debug)]
pub struct Act {
    pub seq: u64,
    pub at: Instant,
    pub subject: Subject,
    pub did: Did,
    /// `None`: it happened, and who did it isn't known here.
    pub by: Option<Who>,
}

#[derive(Default)]
struct Acts {
    seq: u64,
    list: VecDeque<Act>,
}
impl Global for Acts {}

pub fn record(subject: Subject, did: Did, by: Option<Who>, cx: &mut App) {
    let acts = cx.default_global::<Acts>();
    acts.seq += 1;
    let seq = acts.seq;
    // The same act again (a key typed) takes the last one's place, so a
    // burst never pushes out what else is waiting to explain a change.
    if acts.list.back().is_some_and(|last| last.subject == subject && last.did == did && last.by == by) {
        acts.list.pop_back();
    }
    acts.list.push_back(Act { seq, at: Instant::now(), subject, did, by });
    if acts.list.len() > KEPT {
        acts.list.pop_front();
    }
}

/// The user did `did` in tab `tab`.
pub fn by_user(tab: gpui_kit::EntityId, did: Did, cx: &mut App) {
    record(Subject::Tab(tab.as_u64()), did, Some(Who::User), cx);
}

/// A card or question in tab `tab` went with no answer.
pub fn unanswered(tab: gpui_kit::EntityId, cx: &mut App) {
    record(Subject::Tab(tab.as_u64()), Did::Unanswered, None, cx);
}

/// The acts after `seq`, oldest first.
pub fn since(seq: u64, cx: &App) -> Vec<Act> {
    cx.try_global::<Acts>().map(|a| a.list.iter().filter(|x| x.seq > seq).cloned().collect()).unwrap_or_default()
}
