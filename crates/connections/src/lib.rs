//! Connections: saved profiles, live sessions and their status, and the shared
//! activity log. Also owns the New/Edit connection dialog.

mod dialog;
mod model;
mod status;
mod url;

pub use dialog::open_connection_dialog;
pub use jnana_db::SchemaSnapshot;
pub use model::{ConnStatus, Connections, ConnectionsEvent, init};
pub use status::StatusIndicator;
