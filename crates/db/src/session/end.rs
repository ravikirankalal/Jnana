//! Why a server session ended, as far as the session knows, and the words for
//! it that the tab, the terminal, the edit bar and an agent's answer share.
//!
//! Not here: noticing that a session ended (`user.rs`, `session/handle.rs`)
//! and what its end does to the transaction (the core, `session.rs`).

use crate::{DbError, Engine};

/// Why a server session ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionEnd {
    /// The person's cancelling closed the connection: nothing could cancel
    /// the statement on the server, or the server didn't answer.
    Stop,
    /// The same by an agent's Stop: the agent's name.
    AgentStop(String),
    /// The same when Jnana stopped the statement on nobody's request
    /// (quitting stops an agent's code run).
    JnanaStop,
    /// The statement's time limit closed it, the same way.
    TimeLimit,
    /// The person closed or disconnected it, or replaced it (Reconnect).
    Closed,
    /// Jnana closed it after a COMMIT whose outcome nobody can tell.
    UnknownCommit,
    /// Jnana set it aside: it could no longer vouch for the session (a safety
    /// check or a rollback failed, it never answered, or a fault inside
    /// Jnana): the words for why, when there are any.
    SetAside(Option<String>),
    /// The server ended it, and said so: its words, when it gave any.
    Server(Option<String>),
    /// The SSH tunnel to the server closed.
    TunnelClosed,
    /// Not known: the server ended it, or the network dropped.
    Unknown,
}

impl SessionEnd {
    /// What `error`, a failed statement's words, says about the end: the
    /// server's own notice that it ended the session, else not known.
    pub(crate) fn told_by_server(engine: Engine, error: &str) -> Self {
        let said = DbError::parse(engine, error);
        let code = said.sqlstate.as_deref();
        let number = said.code.as_deref();
        let ended = match engine {
            Engine::Postgres => matches!(code, Some("57P01" | "57P02" | "57P03" | "25P03" | "57P05")),
            Engine::MySql => matches!(number, Some("1053" | "1927" | "4031")),
            Engine::Oracle => ["ORA-00028", "ORA-01012", "ORA-01089", "ORA-01092", "ORA-02396", "ORA-02399"]
                .iter()
                .any(|c| error.contains(c)),
        };
        if ended { SessionEnd::Server(error.lines().next().map(str::to_string)) } else { SessionEnd::Unknown }
    }

    /// The end as a sentence's subject and verb: "… while COMMIT ran",
    /// "…, so the server rolls it back".
    pub fn cut(&self) -> &'static str {
        match self {
            SessionEnd::Stop => "Cancelling closed the connection",
            SessionEnd::AgentStop(_) => "An agent’s Stop closed the connection",
            SessionEnd::JnanaStop => "Jnana’s stop closed the connection",
            SessionEnd::TimeLimit => "The time limit closed the connection",
            SessionEnd::Closed => "The connection was closed",
            SessionEnd::UnknownCommit | SessionEnd::SetAside(_) => "Jnana closed the connection",
            SessionEnd::Server(_) => "The server ended the session",
            SessionEnd::TunnelClosed => "The SSH tunnel closed",
            SessionEnd::Unknown => "The connection dropped",
        }
    }

    /// The end as it follows "the session was lost".
    pub fn why(&self) -> String {
        match self {
            SessionEnd::Stop => "cancelling closed it".into(),
            SessionEnd::AgentStop(agent) => format!("{agent}’s Stop closed it"),
            SessionEnd::TimeLimit => "the statement’s time limit closed it".into(),
            SessionEnd::Closed => "it was closed".into(),
            SessionEnd::UnknownCommit => "Jnana closed it after a COMMIT whose outcome is unknown".into(),
            SessionEnd::JnanaStop => "Jnana stopped the statement, which closed it".into(),
            SessionEnd::SetAside(None) => "Jnana closed it: it could not vouch for it".into(),
            SessionEnd::SetAside(Some(words)) => format!("Jnana closed it: {}", words.trim().trim_end_matches('.')),
            SessionEnd::Server(None) => "the server ended it".into(),
            SessionEnd::Server(Some(words)) => format!("the server ended it: {words}"),
            SessionEnd::TunnelClosed => "its SSH tunnel closed".into(),
            SessionEnd::Unknown => "the server ended it or the network dropped".into(),
        }
    }
}

/// What cut a COMMIT off, from why its session ended.
pub fn commit_cut_by(end: Option<&SessionEnd>) -> &'static str {
    end.unwrap_or(&SessionEnd::Unknown).cut()
}
