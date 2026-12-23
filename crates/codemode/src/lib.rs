//! jnana-codemode: code mode's sandbox (Phase 17).
//!
//! Runs an agent's JavaScript (an async arrow function, plain JavaScript) in an
//! embedded QuickJS runtime on its own thread, with:
//! - [`Limits`]: code time (awaited host calls don't count), whole run (waits
//!   for the user don't count), memory (the runtime's heap ceiling) and steps;
//! - an [`Interrupt`] that stops the run (Stop, the agent leaving, Jnana
//!   quitting) through QuickJS's interrupt handler;
//! - a [`Host`] the embedder implements: each `jnana.<tool>(args)` is one step,
//!   answered by `Host::call`; an error answer is thrown as a `JnanaError`
//!   {code, message, hint, data};
//! - `codemode.search` / `codemode.describe` over the tools' JSON schemas
//!   (TypeScript declarations), and `console.log` collected as logs.
//!
//! The code gets no network, files, processes or timers: QuickJS has no such
//! API and this crate adds none. Knows nothing of the app, the database or UI.

mod api;
mod engine;
mod limits;
mod outcome;

pub use api::{ts_type, Api, Guide, SearchHit, ToolSpec};
pub use engine::{Engine, Host, RunHandle};
pub use limits::{Interrupt, LimitKind, Limits, StopBy};
pub use outcome::{
    Finished, HostError, RunError, RunOutcome, StepRef, LOG_CAP_BYTES, RESULT_CAP_BYTES,
};

use sha2::{Digest, Sha256};

/// The SHA-256 of the code, as lowercase hex: the debug reference rows keep
/// (`code_sha`) and the name of the run record's file.
pub fn code_sha(code: &str) -> String {
    let digest = Sha256::digest(code.as_bytes());
    let mut hex = String::with_capacity(64);
    for b in digest {
        hex.push_str(&format!("{b:02x}"));
    }
    hex
}

#[cfg(test)]
mod tests {
    #[test]
    fn code_sha_is_sha256_hex() {
        assert_eq!(
            super::code_sha(""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }
}
