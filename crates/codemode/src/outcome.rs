//! What a run ended with, and the errors that cross the host boundary.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::limits::StopBy;

/// The largest result sent back whole; over it the result's JSON is cut with
/// a note (as long output is today).
pub const RESULT_CAP_BYTES: usize = 100 * 1024;
/// The most log text kept for the answer; later lines are counted, not kept.
pub const LOG_CAP_BYTES: usize = 100 * 1024;

/// An error answer from a host call. In the code it becomes a thrown
/// `JnanaError` with the same `code`, `message`, `hint` (and `data`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HostError {
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    /// The rest of the error answer (e.g. `holder` on `connection_busy`).
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub data: Value,
}

impl HostError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            hint: None,
            data: Value::Null,
        }
    }

    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    pub fn data(mut self, data: Value) -> Self {
        self.data = data;
        self
    }
}

/// The error a run ended with.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RunError {
    /// A JnanaError's code, or `syntax_error`, `bad_code` (not a function, or
    /// TypeScript), `code_error` (any other uncaught exception), `bad_result`
    /// (a result that can't be JSON), `never_settles` (the code awaits a promise
    /// nothing will settle).
    pub code: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub data: Value,
    /// The JavaScript stack, when there is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack: Option<String>,
}

impl RunError {
    pub(crate) fn new(code: &str, message: impl Into<String>, hint: Option<&str>) -> Self {
        Self {
            code: code.to_string(),
            message: message.into(),
            hint: hint.map(str::to_string),
            data: Value::Null,
            stack: None,
        }
    }
}

/// A step that was in flight when the run was stopped: its host call was
/// dropped before it answered.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepRef {
    /// The step's number in the run, from 1.
    pub step: u32,
    pub tool: String,
}

/// How a run ended.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum RunOutcome {
    Completed {
        /// What the function returned, as JSON (`undefined` is `null`).
        result: Value,
        /// Set when the result was cut at [`RESULT_CAP_BYTES`]; `result` is then
        /// the first 100 KB of its JSON text, as a string.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        result_note: Option<String>,
        logs: Vec<String>,
    },
    Error {
        error: RunError,
        logs: Vec<String>,
    },
    Stopped {
        by: StopBy,
        /// The limit named with its value, when `by` is a limit.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hint: Option<String>,
        /// The step whose call was cancelled by the stop, if one was awaited.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        during: Option<StepRef>,
        logs: Vec<String>,
    },
}

impl RunOutcome {
    pub fn logs(&self) -> &[String] {
        match self {
            RunOutcome::Completed { logs, .. }
            | RunOutcome::Error { logs, .. }
            | RunOutcome::Stopped { logs, .. } => logs,
        }
    }

    pub fn stopped_by(&self) -> Option<StopBy> {
        match self {
            RunOutcome::Stopped { by, .. } => Some(*by),
            _ => None,
        }
    }
}

/// A finished run: its outcome and counts.
#[derive(Clone, Debug, PartialEq)]
pub struct Finished {
    pub outcome: RunOutcome,
    /// Calls of `jnana.*` the code made (each one a step), including one cut
    /// short by a stop. A call refused by the steps limit is not counted.
    pub steps: u32,
    /// JavaScript time used.
    pub code_time: Duration,
    /// Wall time of the run.
    pub elapsed: Duration,
}

/// Cut a result over the cap: returns the value to send and the note.
pub(crate) fn cap_result(json: String) -> (Value, Option<String>) {
    if json.len() <= RESULT_CAP_BYTES {
        let value = serde_json::from_str(&json).unwrap_or(Value::String(json));
        return (value, None);
    }
    let mut end = RESULT_CAP_BYTES;
    while !json.is_char_boundary(end) {
        end -= 1;
    }
    let note = format!(
        "The result was {} KB; this is the first 100 KB of its JSON, as text. Return less, or summarise inside the code.",
        json.len().div_ceil(1024)
    );
    (Value::String(json[..end].to_string()), Some(note))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::limits::LimitKind;
    use serde_json::json;

    #[test]
    fn small_results_pass_whole() {
        let (v, note) = cap_result(r#"{"a":[1,2]}"#.into());
        assert_eq!(v, json!({"a":[1,2]}));
        assert!(note.is_none());
    }

    #[test]
    fn big_results_are_cut_with_a_note() {
        let big = format!("\"{}\"", "é".repeat(80_000));
        let (v, note) = cap_result(big);
        let s = v.as_str().unwrap();
        assert!(s.len() <= RESULT_CAP_BYTES);
        assert!(note.unwrap().contains("first 100 KB"));
    }

    #[test]
    fn outcome_serializes_as_the_answer_shape() {
        let o = RunOutcome::Stopped {
            by: StopBy::Limit(LimitKind::Steps),
            message: None,
            hint: None,
            during: None,
            logs: vec![],
        };
        let v = serde_json::to_value(&o).unwrap();
        assert_eq!(v["status"], "stopped");
    }
}
