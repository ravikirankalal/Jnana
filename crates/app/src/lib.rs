//! Jnana's window shell as a library: the binary (`main.rs`) starts it, and
//! the headless UI tests in `tests/` open the same [`Workspace`] in a test
//! window. Feature logic lives in the capability crates; this crate composes
//! them into the window shell.

mod conn_tabs;
pub mod dialogs;
mod history;
mod nav;
mod palette;
mod preferences;
pub mod scripts;
pub mod restore;
mod session;
pub mod workspace;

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
    palette::init(cx);
    scripts::init(cx);
    cx.on_action(|_: &Quit, cx| cx.quit());
}
