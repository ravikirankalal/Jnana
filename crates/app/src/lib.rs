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
pub mod reporting;
pub mod merge;
pub mod menus;
pub mod quit_events;
mod nav;
mod palette;
mod places;
#[cfg(any(test, feature = "test-support"))]
pub use places::keep_in_for_test as keep_places_in_for_test;
mod preferences;
pub mod scripts;
pub mod restore;
pub mod scratch_move;
mod session;
mod startup;
mod terminal_grid;
mod typing;
pub mod update;
pub mod workspace;

/// For crates/shots: draws SQL once so the first capture is highlighted.
#[doc(hidden)]
pub use palette::warm_highlighter;
pub use startup::Startup;
pub use workspace::{ShellCommand, Workspace};

use gpui_kit::App;

/// Initializes every Jnana feature after `gpui_kit::init`: themes, preferences,
/// key bindings, saved connections, the sidebar and the palette.
pub fn init(cx: &mut App) {
    // First: it looks at what earlier runs left, before this one writes.
    scripts::mark_first_start();
    jnana_ui::init(cx);
    jnana_connections::init(cx);
    // Deleting a connection says when text typed there goes with it.
    cx.set_global(jnana_connections::TypedTextKept(workspace::leaving::typed_text_kept));
    jnana_query::txn::init(cx);
    jnana_explorer::init(cx);
    // Terminal tabs: their key bindings (⌃` opens one) and blocks folder.
    jnana_terminal::init(cx);
    terminal_grid::init(cx);
    palette::init(cx);
    merge::bind_keys(cx);
    // Phase 11d: DBeaver's scripts and statements come with its connections.
    dbeaver::init(cx);
    scripts::init(cx);
    // In-place updates: nothing is requested until `update::start`.
    update::init(cx);
    // Crash reports: off until `reporting::start`.
    reporting::init(cx);
    // Quit and Close Window reaching no window handler still save first.
    workspace::leaving::init(cx);
    // The menu bar: after every key binding, whose shortcuts it shows.
    menus::init(cx);
}

/// Whether Jnana has decided to quit: for the headless tests.
#[doc(hidden)]
pub fn quit_requested(cx: &App) -> bool {
    workspace::leaving::quit_requested(cx)
}

/// Jnana's own decision to quit: the one way it tells the platform to.
pub fn quit_now(cx: &mut App) {
    workspace::leaving::quit_now(cx);
}

/// What a quit from the system finds: `true` when it is held for the question
/// ⌘Q shows. For the headless tests.
#[doc(hidden)]
pub fn hold_outside_quit(cx: &mut App) -> bool {
    workspace::leaving::hold_outside_quit(cx)
}

/// The Dock icon (or opening the app again) brings the window forward.
pub fn reopen(cx: &mut App) {
    workspace::leaving::reopen(cx);
}
