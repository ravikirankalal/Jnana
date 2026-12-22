//! A report's fields, and the one function that writes them as the JSON that
//! is sent, shown and stored.
//!
//! Not here: keeping reports (`store.rs`) or posting them (`send.rs`).

use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

/// What is true of this copy of Jnana and the machine. No names, no paths.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Facts {
    pub version: String,
    pub commit: String,
    pub os: String,
    pub os_version: String,
    pub arch: String,
    /// "development" (a debug build) or "production".
    pub environment: String,
}

/// The places in Jnana that report a fault of their own. The code is all
/// that is sent: never an error's text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// A panic that didn't end Jnana.
    CaughtPanic,
    /// The terminal's font warm-up panicked (and was caught).
    TerminalWarmup,
    /// The code sandbox failed on its own account.
    CodeSandbox,
    /// A stop reason that only a stored record may carry was used live.
    CodeStopReason,
    /// A code run's session had no registered name.
    CodeSessionUnnamed,
    /// Replaying a session setting asked for a confirmation.
    ReplayAskedConfirmation,
    /// Applying reviewed grid edits asked for a confirmation.
    EditsAskedConfirmation,
}

impl Fault {
    pub fn code(self) -> &'static str {
        match self {
            Fault::CaughtPanic => "caught-panic",
            Fault::TerminalWarmup => "terminal-warmup",
            Fault::CodeSandbox => "code-sandbox",
            Fault::CodeStopReason => "code-stop-reason",
            Fault::CodeSessionUnnamed => "code-session-unnamed",
            Fault::ReplayAskedConfirmation => "replay-asked-confirmation",
            Fault::EditsAskedConfirmation => "edits-asked-confirmation",
        }
    }
}

/// What happened.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum What {
    /// A panic: where in Jnana's source, and the functions on the stack,
    /// innermost first. Never the panic's message.
    Panic { file: Option<String>, line: Option<u32>, functions: Vec<String> },
    /// A crash macOS reported: function names only.
    SystemCrash { functions: Vec<String> },
    /// A fault Jnana caught, by its code.
    Internal { code: String },
    /// The words the user typed.
    Problem { words: String },
}

/// The three kinds of report.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Crash,
    Internal,
    Problem,
}

impl Kind {
    fn tag(self) -> &'static str {
        match self {
            Kind::Crash => "crash",
            Kind::Internal => "internal",
            Kind::Problem => "problem",
        }
    }
}

/// The report as it is sent. `fatal` says whether a panic ended Jnana.
pub(crate) fn text(facts: &Facts, install: &str, id: Uuid, at: DateTime<Utc>, what: &What, fatal: bool) -> String {
    let kind = kind(what, fatal);
    let commit = if facts.commit.is_empty() { String::new() } else { format!("+{}", facts.commit) };
    let mut event = json!({
        "event_id": id.simple().to_string(),
        "timestamp": at.to_rfc3339_opts(SecondsFormat::Secs, true),
        "platform": "rust",
        "level": match kind { Kind::Crash => "fatal", Kind::Internal => "error", Kind::Problem => "info" },
        "release": format!("jnana@{}{commit}", facts.version),
        "environment": facts.environment,
        "tags": { "kind": kind.tag() },
        "user": { "id": install },
        "contexts": {
            "os": { "name": facts.os, "version": facts.os_version },
            "device": { "arch": facts.arch },
        },
    });
    match what {
        What::Panic { file, line, functions } => {
            let mut frames = frames(functions);
            // The panic's own place goes on the innermost frame.
            if let Some(file) = file {
                if frames.is_empty() {
                    frames.push(json!({}));
                }
                if let Some(inner) = frames.last_mut() {
                    inner["filename"] = json!(file);
                    inner["lineno"] = json!(line);
                }
            }
            event["exception"] = exception("panic", frames);
            if !fatal {
                event["tags"]["code"] = json!(Fault::CaughtPanic.code());
            }
        }
        What::SystemCrash { functions } => event["exception"] = exception("system crash", frames(functions)),
        What::Internal { code } => {
            event["message"] = json!({ "formatted": code });
            event["tags"]["code"] = json!(code);
        }
        What::Problem { words } => event["message"] = json!({ "formatted": words }),
    }
    serde_json::to_string_pretty(&event).unwrap_or_default()
}

pub(crate) fn kind(what: &What, fatal: bool) -> Kind {
    match what {
        What::Panic { .. } if fatal => Kind::Crash,
        What::Panic { .. } | What::Internal { .. } => Kind::Internal,
        What::SystemCrash { .. } => Kind::Crash,
        What::Problem { .. } => Kind::Problem,
    }
}

/// Sentry's order: the outermost call first.
fn frames(functions: &[String]) -> Vec<Value> {
    functions.iter().rev().map(|f| json!({ "function": f })).collect()
}

fn exception(kind: &str, frames: Vec<Value>) -> Value {
    json!({ "values": [{ "type": kind, "stacktrace": { "frames": frames } }] })
}
