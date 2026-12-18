//! Feature panes one feature embeds in another, registered by the shell
//! (phase 4 step 7.2): a query tab shows the Activity pane without depending
//! on the Activity crate.

use std::rc::Rc;

use gpui_kit::{AnyView, App, Global, Window};

/// The Activity pane as a query tab embeds it: the view, and its row count
/// for the tab label.
#[derive(Clone)]
pub struct ActivityPane {
    pub view: AnyView,
    pub count: Rc<dyn Fn(&App) -> usize>,
}

struct ActivityFactory(fn(&mut Window, &mut App) -> ActivityPane);
impl Global for ActivityFactory {}

/// The shell registers how an Activity pane is made, once at startup.
pub fn register_activity(factory: fn(&mut Window, &mut App) -> ActivityPane, cx: &mut App) {
    cx.set_global(ActivityFactory(factory));
}

/// A new Activity pane, when the shell registered one.
pub fn activity(window: &mut Window, cx: &mut App) -> Option<ActivityPane> {
    let factory = cx.try_global::<ActivityFactory>()?.0;
    Some(factory(window, cx))
}

/// Which log entries a scoped Activity pane keeps (phase 22: one table
/// tab's own, for its docked panel).
pub type ActivityScope = Rc<dyn Fn(&jnana_db::ActivityEntry) -> bool>;

/// How the transaction a logged write ran in ended, as the pane's owner
/// knows it (phase 23: a query tab tracks its own transactions). The pane
/// asks it per row and marks the write "· committed" or "· rolled back"
/// ([`crate::system::ActivityRunRow::ended`]); `None`: not ended, or not
/// known here. The pane never works it out itself, so the owner's one copy
/// of the fact is the only one.
pub type ActivityEnded = Rc<dyn Fn(&jnana_db::ActivityEntry) -> Option<crate::system::TxnEnding>>;

type ScopedFactory = fn(ActivityScope, Option<ActivityEnded>, &mut Window, &mut App) -> ActivityPane;

struct ScopedActivityFactory(ScopedFactory);
impl Global for ScopedActivityFactory {}

/// The shell registers how a scoped Activity pane is made, once at startup.
pub fn register_activity_for(factory: ScopedFactory, cx: &mut App) {
    cx.set_global(ScopedActivityFactory(factory));
}

/// A new Activity pane showing only the entries `scope` keeps, its count
/// theirs, each write marked with how its transaction `ended` (`None`: no
/// marks); `None` until the shell registered one.
pub fn activity_for(scope: ActivityScope, ended: Option<ActivityEnded>, window: &mut Window, cx: &mut App) -> Option<ActivityPane> {
    let factory = cx.try_global::<ScopedActivityFactory>()?.0;
    Some(factory(scope, ended, window, cx))
}
