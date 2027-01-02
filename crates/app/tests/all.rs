//! The headless UI suite as one test binary (each file under `tests/` used
//! to link its own ~1.4 GB binary). Run: `cargo test -p jnana --test app`,
//! or one file's tests with `cargo test -p jnana --test app <module>::`.
//!
//! `first_run`, `start_view` and `startup_restore` stay separate binaries:
//! the tests here run as threads of one process over one settings folder,
//! and those three change it for everyone (`first_run` deletes the shared
//! saved profile, `start_view` adds and deletes profiles, `startup_restore`
//! unsets `JNANA_NO_SESSION`).

mod common;

mod agent_page;
mod agent_prefs;
#[cfg(unix)]
mod agent_state;
mod agent_keys;
mod agent_kept;
#[cfg(unix)]
mod agent_stop;
#[cfg(unix)]
mod agent_truth;
#[cfg(unix)]
mod agent_tables;
mod batch_c;
mod clear_history;
mod cli;
mod close_connection;
mod connections;
mod dialog_focus;
mod edit_schema_tab;
mod file_cases;
mod follow_keys;
mod frequently_opened;
mod grid;
mod import;
mod layout_memory;
mod leaving;
mod menus;
mod merge;
mod table_details;
#[cfg(all(feature = "mocks", debug_assertions))]
mod mocks_window;
mod palette;
mod palette_focus;
#[cfg(unix)]
mod panels;
mod panels_cached;
mod reconnect;
mod refused_buttons;
mod reporting;
mod reopen_tabs;
mod schema_tab;
mod session_events;
mod sessions;
mod status_bar;
mod tab_order;
mod tab_strip;
mod tabs_without_scratch;
mod terminal;
mod terminal_prefs;
mod title_bar;
mod ui;
mod update;
