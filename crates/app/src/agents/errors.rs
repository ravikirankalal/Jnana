//! One error shape for every agent tool and the bridge (phase 14d,
//! docs/PHASE14.md): a refusal is `{ "code", "message", "hint"? }`, sent as
//! the JSON text of the MCP error result. `code` comes from [`Code`], so an
//! agent can act on it without reading the message.
//!
//! Tools return [`AgentError`] (see `tools::Res`); it becomes text only at
//! the socket ([`AgentError::text`]) and is read back by the bridge
//! ([`AgentError::from_text`]).

use std::fmt;

use serde_json::{Value, json};

/// Why a tool refused, as one word.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Code {
    /// The connection is hidden from agents, or the agent has no access.
    NoAccess,
    /// A write with read access.
    ReadOnly,
    /// The user must act first (a dialog, an approval).
    NeedsUser,
    /// A tool that can't run inside an open transaction.
    TransactionOpen,
    /// No terminal open, or the handle is unknown.
    NoTerminal,
    /// Someone else's terminal or file where the agent's own is needed.
    NotYours,
    /// A missing or invalid argument; the hint names it.
    BadArgs,
    /// More names than statements (14c).
    NamesExtra,
    /// The user said no (Don't run, Not now, Deny).
    Declined,
    /// A run or wait passed its time.
    Timeout,
    /// The connection or the agent's session is gone.
    Disconnected,
    /// Jnana's window or the app is gone.
    JnanaGone,
    /// A bug; the message says what.
    Internal,
    /// Another agent holds the connection (14i).
    ConnectionBusy,
    /// The agent has as many terminals as it may open (14k).
    TooManyTerminals,
    /// No agent session to resume (14j).
    NoSession,
    /// The agent's own terminal or file is still running.
    Busy,
    /// The server refused (a catalog read); the message is its words.
    DbError,
    /// No file open, or the file handle is unknown.
    NoFile,
    /// The terminal is still connecting (waiting for the keychain, say);
    /// the message says why, and `retry_after_ms` when to call again.
    Connecting,
    /// Edits wait unsaved in a table tab; the call would drop them.
    UnsavedChanges,
    /// A table tab changed since the agent looked; nothing was run.
    TabChanged,
    /// A confirmation (Run anyway, Run it, a typed name) blocks Jnana's
    /// window: nothing acts there until the user answers it.
    UserPromptOpen,
    /// A tool before `register`: the session has no name yet (17g).
    NeedsName,
    /// The name asked for is another live or held session's (17g).
    NameTaken,
    /// The agent's uncommitted writes were rolled back behind it; its next
    /// write or COMMIT is not sent, once.
    TransactionLost,
}

impl Code {
    /// Every code, in the order the plan lists them.
    pub const ALL: [Code; 26] = [
        Code::NoAccess,
        Code::ReadOnly,
        Code::NeedsUser,
        Code::TransactionOpen,
        Code::NoTerminal,
        Code::NotYours,
        Code::BadArgs,
        Code::NamesExtra,
        Code::Declined,
        Code::Timeout,
        Code::Disconnected,
        Code::JnanaGone,
        Code::Internal,
        Code::ConnectionBusy,
        Code::TooManyTerminals,
        Code::NoSession,
        Code::Busy,
        Code::DbError,
        Code::NoFile,
        Code::Connecting,
        Code::UnsavedChanges,
        Code::TabChanged,
        Code::UserPromptOpen,
        Code::NeedsName,
        Code::NameTaken,
        Code::TransactionLost,
    ];

    /// The word an agent reads (snake_case).
    pub fn word(self) -> &'static str {
        match self {
            Code::NoAccess => "no_access",
            Code::ReadOnly => "read_only",
            Code::NeedsUser => "needs_user",
            Code::TransactionOpen => "transaction_open",
            Code::NoTerminal => "no_terminal",
            Code::NotYours => "not_yours",
            Code::BadArgs => "bad_args",
            Code::NamesExtra => "names_extra",
            Code::Declined => "declined",
            Code::Timeout => "timeout",
            Code::Disconnected => "disconnected",
            Code::JnanaGone => "jnana_gone",
            Code::Internal => "internal",
            Code::ConnectionBusy => "connection_busy",
            Code::TooManyTerminals => "too_many_terminals",
            Code::NoSession => "no_session",
            Code::Busy => "busy",
            Code::DbError => "db_error",
            Code::NoFile => "no_file",
            Code::Connecting => "connecting",
            Code::UnsavedChanges => "unsaved_changes",
            Code::TabChanged => "tab_changed",
            Code::UserPromptOpen => "user_prompt_open",
            Code::NeedsName => "needs_name",
            Code::NameTaken => "name_taken",
            Code::TransactionLost => "transaction_lost",
        }
    }

    pub fn from_word(word: &str) -> Option<Code> {
        Code::ALL.into_iter().find(|c| c.word() == word)
    }
}

impl fmt::Display for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.word())
    }
}

/// A tool's refusal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentError {
    pub code: Code,
    pub message: String,
    pub hint: Option<String>,
    /// When to call again, for a wait with no end Jnana can promise
    /// (`connecting`).
    pub retry_after_ms: Option<u64>,
    /// `connection_busy` from a session that left: when its hold frees
    /// (local time), unless that agent resumes.
    pub frees_at: Option<String>,
    /// More fields of the refusal (`user_prompt_open`: `prompt`, `request`,
    /// `next`), merged into its JSON.
    pub extra: Option<Value>,
}

/// A refusal with `code` and `message`; add a hint with [`AgentError::hint`].
pub fn err(code: Code, message: impl Into<String>) -> AgentError {
    AgentError { code, message: message.into(), hint: None, retry_after_ms: None, frees_at: None, extra: None }
}

/// A missing or invalid argument: `bad_args`, the hint naming `arg`.
pub fn bad_args(arg: &str, message: impl Into<String>) -> AgentError {
    err(Code::BadArgs, message).hint(format!("argument: {arg}"))
}

/// Jnana's window went away while a tool used it.
pub fn window_gone(e: impl fmt::Display) -> AgentError {
    err(Code::JnanaGone, format!("Jnana's window is gone: {e}"))
}

/// The window has no workspace yet (Jnana is starting).
pub fn still_opening() -> AgentError {
    err(Code::JnanaGone, "Jnana's window is still opening; try again").hint("call again in a moment")
}

/// The client is no longer connected to Jnana.
pub fn client_gone() -> AgentError {
    err(Code::Disconnected, "you were disconnected")
}

/// The agent's own terminal or file is busy with a run.
pub fn busy(message: impl Into<String>) -> AgentError {
    err(Code::Busy, message)
}

/// A refusal worded by a terminal or query tab (`ask_approval`,
/// `ask_to_run`, `annotate`, `agent_query`…), with its code: someone else's
/// terminal is `not_yours`, a card still waiting for the user is
/// `needs_user`, anything else an argument the tab couldn't use.
pub fn tab_refusal(message: String) -> AgentError {
    if message.contains("not an agent's terminal") {
        err(Code::NotYours, message)
    } else if message.contains("hasn't answered") {
        err(Code::NeedsUser, message)
    } else {
        err(Code::BadArgs, message)
    }
}

impl AgentError {
    /// What the agent can do about it.
    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// Call again after `ms` (`retry_after_ms`).
    pub fn retry_after(mut self, ms: u64) -> Self {
        self.retry_after_ms = Some(ms);
        self
    }

    /// `{ "code", "message", "hint"? }`.
    pub fn to_json(&self) -> Value {
        let mut v = json!({ "code": self.code.word(), "message": self.message });
        if let Some(hint) = &self.hint {
            v["hint"] = json!(hint);
        }
        if let Some(ms) = self.retry_after_ms {
            v["retry_after_ms"] = json!(ms);
        }
        if let Some(at) = &self.frees_at {
            v["frees_at"] = json!(at);
        }
        if let Some(Value::Object(extra)) = &self.extra {
            for (k, x) in extra {
                if v.get(k).is_none() {
                    v[k] = x.clone();
                }
            }
        }
        v
    }

    /// More fields for its JSON (`extra`).
    pub fn with(mut self, extra: Value) -> Self {
        self.extra = Some(extra);
        self
    }

    /// The JSON text, as the MCP error result carries it.
    pub fn text(&self) -> String {
        self.to_json().to_string()
    }

    /// Reads a refusal back from its JSON (an object, or its text). Plain
    /// text (an older Jnana) is kept as the message of an `internal` one.
    pub fn from_value(v: &Value) -> AgentError {
        match v {
            Value::String(s) => AgentError::from_text(s),
            Value::Object(_) => {
                let code = v.get("code").and_then(Value::as_str).and_then(Code::from_word);
                let message = v.get("message").and_then(Value::as_str);
                match (code, message) {
                    (Some(code), Some(message)) => AgentError {
                        code,
                        message: message.to_string(),
                        hint: v.get("hint").and_then(Value::as_str).map(str::to_string),
                        retry_after_ms: v.get("retry_after_ms").and_then(Value::as_u64),
                        frees_at: v.get("frees_at").and_then(Value::as_str).map(str::to_string),
                        extra: {
                            let known = ["code", "message", "hint", "retry_after_ms", "frees_at"];
                            let rest: serde_json::Map<String, Value> =
                                v.as_object().into_iter().flatten().filter(|(k, _)| !known.contains(&k.as_str())).map(|(k, x)| (k.clone(), x.clone())).collect();
                            (!rest.is_empty()).then_some(Value::Object(rest))
                        },
                    },
                    _ => err(Code::Internal, v.to_string()),
                }
            }
            Value::Null => err(Code::Internal, "Jnana answered with an error"),
            other => err(Code::Internal, other.to_string()),
        }
    }

    /// See [`AgentError::from_value`].
    pub fn from_text(text: &str) -> AgentError {
        match serde_json::from_str::<Value>(text) {
            Ok(v @ Value::Object(_)) => AgentError::from_value(&v),
            _ => err(Code::Internal, text),
        }
    }
}

impl fmt::Display for AgentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text())
    }
}

impl std::error::Error for AgentError {}

impl From<AgentError> for String {
    fn from(e: AgentError) -> String {
        e.text()
    }
}

impl From<AgentError> for Value {
    fn from(e: AgentError) -> Value {
        e.to_json()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_code_has_its_documented_word() {
        let words: Vec<&str> = Code::ALL.iter().map(|c| c.word()).collect();
        assert_eq!(
            words,
            [
                "no_access",
                "read_only",
                "needs_user",
                "transaction_open",
                "no_terminal",
                "not_yours",
                "bad_args",
                "names_extra",
                "declined",
                "timeout",
                "disconnected",
                "jnana_gone",
                "internal",
                "connection_busy",
                "too_many_terminals",
                "no_session",
                "busy",
                "db_error",
                "no_file",
                "connecting",
                "unsaved_changes",
                "tab_changed",
                "user_prompt_open",
                "needs_name",
                "name_taken",
                "transaction_lost",
            ]
        );
        for code in Code::ALL {
            assert_eq!(Code::from_word(code.word()), Some(code));
            assert_eq!(code.to_string(), code.word());
        }
        assert_eq!(Code::from_word("refused"), None);
    }

    #[test]
    fn the_builder_makes_the_one_shape() {
        let plain = err(Code::NoTerminal, "you have no terminal open; call open_terminal first");
        assert_eq!(plain.to_json(), json!({ "code": "no_terminal", "message": "you have no terminal open; call open_terminal first" }));
        assert!(plain.to_json().get("hint").is_none(), "no hint, no key");

        let hinted = bad_args("sql", "\"sql\" is required");
        assert_eq!(hinted.to_json(), json!({ "code": "bad_args", "message": "\"sql\" is required", "hint": "argument: sql" }));

        let text: String = hinted.clone().into();
        assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), hinted.to_json());
        assert_eq!(hinted.to_string(), text);
        assert_eq!(AgentError::from_text(&text), hinted);
        assert_eq!(AgentError::from_value(&hinted.to_json()), hinted);
    }

    #[test]
    fn plain_text_reads_back_as_internal() {
        let e = AgentError::from_text("something broke");
        assert_eq!(e.code, Code::Internal);
        assert_eq!(e.message, "something broke");
        assert_eq!(AgentError::from_value(&json!({ "code": "nonsense", "message": "x" })).code, Code::Internal);
    }

    #[test]
    fn helpers_carry_their_codes() {
        assert_eq!(window_gone("closed").code, Code::JnanaGone);
        assert_eq!(still_opening().code, Code::JnanaGone);
        assert_eq!(client_gone().code, Code::Disconnected);
        assert_eq!(busy("the terminal is still running").code, Code::Busy);
        assert_eq!(tab_refusal("not an agent's terminal".into()).code, Code::NotYours);
        assert_eq!(tab_refusal("the user hasn't answered your last write yet".into()).code, Code::NeedsUser);
        assert_eq!(tab_refusal("no block 9 in this terminal".into()).code, Code::BadArgs);
    }

    #[test]
    fn connecting_says_when_to_call_again() {
        let e = err(Code::Connecting, "Waiting for the keychain").retry_after(3000);
        assert_eq!(e.to_json(), json!({ "code": "connecting", "message": "Waiting for the keychain", "retry_after_ms": 3000 }));
        assert_eq!(AgentError::from_value(&e.to_json()), e, "it reads back");
        assert!(err(Code::Busy, "x").to_json().get("retry_after_ms").is_none());
    }
}
