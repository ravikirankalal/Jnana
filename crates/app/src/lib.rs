//! Jnana's window shell as a library: the binary (`main.rs`) starts it, and
//! the headless UI tests in `tests/` open the same [`Workspace`] in a test
//! window. Feature logic lives in the capability crates; this crate composes
//! them into the window shell.

/// AI agents over MCP (docs/AGENTS.md), every build: `main.rs` runs its
/// bridge for `--mcp` and starts its service once the window is open; it
/// listens only while Preferences › Agents allows it.
#[cfg(unix)]
pub mod agents;
/// What agents did on each connection: steps and state (the Agent page's
/// record).
pub mod agent_steps;
/// The agent's status per session (canvas agent-status): working, active,
/// waiting, idle, left but holding, as every surface shows it.
pub mod agent_status;
/// The Agent page's log (canvas agent activity): each entry's words and
/// look, its threads, breaks and filters. Pure: the workspace draws it.
pub mod agent_log;
/// The automation driver (docs/AUTOMATION.md): debug builds only, off
/// unless `JNANA_AUTOMATION=1`. `main.rs` runs its bridge for
/// `--automation-mcp` and starts its server once the window is open.
#[cfg(all(debug_assertions, unix))]
pub mod automation;
mod conn_tabs;
/// The Mocks window: crates/mocks's boards, a dev tool (palette: Show
/// mocks). Debug builds with the `mocks` feature only.
#[cfg(all(feature = "mocks", debug_assertions))]
pub mod mocks_view;
pub mod dbeaver;
pub mod dialogs;
pub mod import_dbeaver;
pub mod merge;
mod nav;
mod palette;
mod preferences;
pub mod scripts;
pub mod restore;
pub mod scratch;
mod session;
mod startup;
pub mod workspace;

/// For crates/shots: draws SQL once so the first capture is highlighted.
#[doc(hidden)]
pub use palette::warm_highlighter;
pub use startup::Startup;
pub use workspace::{ShellCommand, Workspace};

use gpui_kit::App;
use jnana_ui::actions::Quit;

/// Initializes every Jnana feature after `gpui_kit::init`: themes, preferences,
/// key bindings, saved connections, the sidebar and the palette.
pub fn init(cx: &mut App) {
    jnana_ui::init(cx);
    jnana_connections::init(cx);
    jnana_query::txn::init(cx);
    jnana_explorer::init(cx);
    // Terminal tabs: their key bindings (⌃` opens one) and blocks folder.
    jnana_terminal::init(cx);
    // History tabs (phase 7): their key bindings.
    jnana_history::init(cx);
    palette::init(cx);
    merge::bind_keys(cx);
    // Phase 11d: DBeaver's scripts and statements come with its connections.
    dbeaver::init(cx);
    scripts::init(cx);
    scratch::init(cx);
    // Query tabs embed the Activity pane through the shell (they don't
    // depend on the Activity crate).
    jnana_ui::panes::register_activity(activity_pane, cx);
    // Phase 22: a table tab's docked Activity, its own entries only.
    jnana_ui::panes::register_activity_for(scoped_activity_pane, cx);
    cx.on_action(|_: &Quit, cx| cx.quit());
}

/// A new Activity pane keeping only the entries `scope` accepts; its count
/// is theirs (the log's total would count every tab).
fn scoped_activity_pane(
    scope: jnana_ui::panes::ActivityScope,
    ended: Option<jnana_ui::panes::ActivityEnded>,
    window: &mut gpui_kit::Window,
    cx: &mut App,
) -> jnana_ui::panes::ActivityPane {
    use gpui_kit::AppContext as _;
    let view = cx.new(|cx| jnana_activity::ActivityView::scoped(scope, window, cx).with_ended(ended));
    let counted = view.clone();
    jnana_ui::panes::ActivityPane { view: view.into(), count: std::rc::Rc::new(move |cx| counted.read(cx).count(cx)) }
}

/// A new Activity pane for a query tab.
fn activity_pane(window: &mut gpui_kit::Window, cx: &mut App) -> jnana_ui::panes::ActivityPane {
    use gpui_kit::AppContext as _;
    let view = cx.new(|cx| jnana_activity::ActivityView::new(window, cx));
    // The badge counts what the log holds, drawn or not.
    jnana_ui::panes::ActivityPane { view: view.into(), count: std::rc::Rc::new(jnana_activity::ActivityView::logged_count) }
}
