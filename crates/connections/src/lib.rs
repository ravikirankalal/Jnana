//! Connections: saved profiles, live sessions and their status, and the shared
//! activity log. Also owns the New / Edit / Duplicate connection dialog and
//! the first-run start screen.

// The adapter mirrors the whole phase 3 contract; parts the dialog doesn't
// call yet stay for the swap to `jnana-db`.
#[allow(dead_code)]
mod core_api;
mod dialog;
mod model;
mod projection;
pub mod sessions;
mod status;

pub use dialog::{Mode, Section, StartView, open_connection_dialog};
pub use jnana_db::SchemaSnapshot;
pub use model::{ConnStatus, Connections, ConnectionsEvent, MetaSource, SessionView};
pub use projection::{SessionKey, SessionNotice, TxnEnding};
pub use sessions::{AttachError, LeaveError, TabRole, session_id_label};
pub use status::StatusIndicator;

/// Loads the saved profiles (see [`Connections`]) and binds the dialog's keys.
pub fn init(cx: &mut gpui_kit::App) {
    model::init(cx);
    dialog::bind_keys(cx);
}
