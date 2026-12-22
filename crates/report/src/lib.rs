//! Crash and bug reports (phase 27, docs/PHASE27.md): everything about a
//! report that needs no screen.
//!
//! A report is built from a fixed list of fields; anything not named in
//! [`Facts`] or [`What`] is not in it. There is no Sentry SDK.
//!
//! - `event.rs`: the fields, and the one place a report's text is written.
//! - `store.rs`: the files under `<folder>/reports/`.
//! - `reporter.rs`: consent, a run's start and end, sending.
//! - `send.rs`: Sentry's envelope, posted with the system's `curl`.
//! - `capture.rs`: the panic hook and Jnana's own internal errors.
//! - `macos.rs`: function names from macOS's crash report.
//!
//! Not here: asking the user, the dialogs and the Preferences group
//! (`crates/app`).

mod capture;
mod event;
mod macos;
mod reporter;
mod send;
mod store;

pub use capture::{caught, fault, install, installed, on_fault};
pub use event::{Facts, Fault, Kind, What};
pub use reporter::{Reporter, Setup};
pub use send::{Curl, DSN, Dsn, Transport};
pub use store::{Sent, Waiting};
