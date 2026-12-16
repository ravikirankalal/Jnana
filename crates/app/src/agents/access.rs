//! What an agent may do on a connection: the same everywhere, Production
//! included (the user, 16 Dec: "access by environment" is gone). Reads run
//! at once; each write asks with the card (Deny · Always allow · Allow)
//! unless Always allow covers it; a connection marked read only refuses
//! writes, for agents as for the user.

use jnana_db::ConnectionProfile;

/// An agent's access to one connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentAccess {
    /// The connection is read only: reads run, writes are refused.
    ReadOnly,
    /// Reads run; each write asks the user (or Always allow covers it).
    AskWrites,
}

impl AgentAccess {
    /// For people ("Ask before writes").
    pub fn label(self) -> &'static str {
        match self {
            AgentAccess::ReadOnly => "Read only",
            AgentAccess::AskWrites => "Ask before writes",
        }
    }

    /// For agents' answers ("ask_writes").
    pub fn word(self) -> &'static str {
        match self {
            AgentAccess::ReadOnly => "read_only",
            AgentAccess::AskWrites => "ask_writes",
        }
    }
}

/// An agent's access to `profile`.
pub fn access_of(profile: &ConnectionProfile) -> AgentAccess {
    if profile.read_only { AgentAccess::ReadOnly } else { AgentAccess::AskWrites }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jnana_db::{Engine, Environment};

    #[test]
    fn production_is_like_any_connection() {
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.environment = Some(Environment::Production);
        assert_eq!(access_of(&p), AgentAccess::AskWrites, "reads run, writes ask");
        p.read_only = true;
        assert_eq!(access_of(&p), AgentAccess::ReadOnly);
    }
}
