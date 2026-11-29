//! Connections: saved profiles, live sessions and their status, and the shared
//! activity log. Also owns the New/Edit connection dialog.

mod dialog;
mod model;
mod status;

pub use dialog::open_connection_dialog;
pub use model::{Connections, ConnectionsEvent, SessionStatus, init};
pub use status::StatusIndicator;
