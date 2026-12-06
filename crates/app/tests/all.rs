//! The headless UI suite as one test binary (each file under `tests/` used
//! to link its own ~1.4 GB binary). Run: `cargo test -p jnana --test app`,
//! or one file's tests with `cargo test -p jnana --test app <module>::`.
//!
//! `start_view` and `startup_restore` stay separate binaries: the first adds
//! and deletes the saved profiles the others share, the second unsets
//! `JNANA_NO_SESSION` for its process.

mod common;

mod batch_c;
mod clear_history;
mod connections;
mod first_run;
mod grid;
mod history_tab;
mod layout_memory;
mod palette;
mod palette_focus;
mod scratch;
mod session_events;
mod sessions;
mod terminal;
mod title_bar;
mod ui;
