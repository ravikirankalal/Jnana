//! Connections, in five models (phase 4 step 7.1): [`ProfileStore`] (saved
//! profiles), [`ConnectionRegistry`] (live connections, the projection of
//! their sessions, attachments), [`SchemaCatalog`] (each connection's
//! objects, versioned), [`ForeignKeys`] (its foreign keys) and
//! [`StatementLog`] (the statement ring, read by sequence number). Also owns the New / Edit / Duplicate connection dialog,
//! the first-run start screen, the session list and the schema menu.

pub mod acts;
mod core_api;
pub mod catalog;
pub mod connect_box;
pub mod copy_log;
mod dialog;
pub mod discovery;
pub mod doors;
pub mod groups_ui;
pub mod keys;
pub mod log;
pub mod merge;
mod model;
pub mod profiles;
mod projection;
pub mod schema_menu;
pub mod password_prompt;
pub mod places;
pub mod pool_ui;
pub mod sessions;
mod sign_in_queue;
#[cfg(any(test, feature = "test-support"))]
mod session_hooks;
mod ssh_asks;
mod start_view;
mod status;
mod typed;

pub use discovery::{Discovery, DiscoveryEvent, PlaceState, PlaceStatus, Progress, SignIn};
pub use dialog::{Mode, Section, TypedTextKept, confirm_delete_connection, open_connection_dialog, open_new_connection_in};
pub use places::open_where_jnana_looks;
pub use start_view::{StartView, status_words, trouble_count};
pub use typed::{Address, Field, Typed, hides_typed, read_typed};
pub use ssh_asks::refusal::changed_key_box;
pub use ssh_asks::{SshAsks, act as answer_ssh_wait, attend as attend_ssh, button_words as ssh_button_words, row_words as ssh_row_words, strip_words as ssh_strip_words};
pub use connect_box::{ConnectBox, connect_box_up};
pub use copy_log::CopyLog;
pub use jnana_db::SchemaSnapshot;
pub use catalog::{CatalogEntry, CatalogEvent, CatalogState, SchemaCatalog};
pub use keys::{ForeignKeys, Known};
pub use jnana_db::LogPage;
pub use log::{LogEvent, StatementLog};
pub use model::{Asked, ConnStatus, ConnectionRegistry, KEYCHAIN_WAIT, MetaSource, RegistryEvent, SessionView, borrower};
pub use profiles::{OpenStateHook, PassOutcome, ProfileEvent, ProfileStore, group_label, normalize_group};
pub use schema_menu::SchemaMenu;
pub use projection::{SessionKey, SessionNotice, TxnEnding};
pub use sessions::session_id_label;
pub use sign_in_queue::{SignInOwner, SignInQueue};
pub use status::StatusIndicator;

/// Installs the four models (loading the saved profiles) and binds the dialog's keys.
pub fn init(cx: &mut gpui_kit::App) {
    model::init(cx);
    dialog::bind_keys(cx);
    start_view::bind_keys(cx);
}
