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

struct ScopedActivityFactory(fn(ActivityScope, &mut Window, &mut App) -> ActivityPane);
impl Global for ScopedActivityFactory {}

/// The shell registers how a scoped Activity pane is made, once at startup.
pub fn register_activity_for(factory: fn(ActivityScope, &mut Window, &mut App) -> ActivityPane, cx: &mut App) {
    cx.set_global(ScopedActivityFactory(factory));
}

/// A new Activity pane showing only the entries `scope` keeps, its count
/// theirs; `None` until the shell registered one.
pub fn activity_for(scope: ActivityScope, window: &mut Window, cx: &mut App) -> Option<ActivityPane> {
    let factory = cx.try_global::<ScopedActivityFactory>()?.0;
    Some(factory(scope, window, cx))
}
