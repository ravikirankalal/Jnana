//! What AI agents may do over MCP (docs/AGENTS.md): Preferences › Agents.
//! Pure data and rules; the app's `agents` module serves the socket, asks
//! the user and opens the agents' terminals.

use serde::{Deserialize, Serialize};

use crate::{AgentSession, ConnectionProfile, Environment};

/// What an agent may do on a connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentAccess {
    /// The connection is not shown to agents, and nothing runs there.
    None,
    /// Reads only: the agent's sessions are read-only.
    ReadOnly,
    /// Reads run at once; each write waits for the user's OK, shown with a
    /// dry run (issue #85). The agent's session is not read-only.
    AskWrites,
    /// Reads and writes, under the same gate as the user (Production
    /// confirmations come to the user).
    ReadWrite,
}

impl AgentAccess {
    pub const ALL: [AgentAccess; 4] = [AgentAccess::None, AgentAccess::ReadOnly, AgentAccess::AskWrites, AgentAccess::ReadWrite];

    pub fn label(self) -> &'static str {
        match self {
            AgentAccess::None => "No access",
            AgentAccess::ReadOnly => "Read only",
            AgentAccess::AskWrites => "Ask before writes",
            AgentAccess::ReadWrite => "Read and write",
        }
    }

    /// The word agents get in `list_connections`.
    pub fn word(self) -> &'static str {
        match self {
            AgentAccess::None => "none",
            AgentAccess::ReadOnly => "read_only",
            AgentAccess::AskWrites => "ask_writes",
            AgentAccess::ReadWrite => "read_write",
        }
    }
}

/// Access per environment; a connection with none set uses `unset`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentAccessByEnvironment {
    pub production: AgentAccess,
    pub staging: AgentAccess,
    pub development: AgentAccess,
    pub local: AgentAccess,
    pub unset: AgentAccess,
}

impl Default for AgentAccessByEnvironment {
    fn default() -> Self {
        Self {
            production: AgentAccess::None,
            staging: AgentAccess::AskWrites,
            development: AgentAccess::ReadWrite,
            local: AgentAccess::ReadWrite,
            unset: AgentAccess::AskWrites,
        }
    }
}

impl AgentAccessByEnvironment {
    pub fn get(&self, env: Option<Environment>) -> AgentAccess {
        match env {
            Some(Environment::Production) => self.production,
            Some(Environment::Staging) => self.staging,
            Some(Environment::Development) => self.development,
            Some(Environment::Local) => self.local,
            None => self.unset,
        }
    }

    pub fn set(&mut self, env: Option<Environment>, access: AgentAccess) {
        let slot = match env {
            Some(Environment::Production) => &mut self.production,
            Some(Environment::Staging) => &mut self.staging,
            Some(Environment::Development) => &mut self.development,
            Some(Environment::Local) => &mut self.local,
            None => &mut self.unset,
        };
        *slot = access;
    }
}

/// A client the user allowed: by the name it gave and the program it ran
/// from. A client is the same one only when both match.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AllowedClient {
    pub name: String,
    /// The program that started `jnana --mcp` (absolute path), as the
    /// operating system reports it; empty when it could not be read.
    pub path: String,
    /// When the user allowed it (RFC 3339).
    pub allowed_at: String,
    /// When it last connected (RFC 3339).
    #[serde(default)]
    pub last_seen: Option<String>,
    /// "Always allow this agent" (phase 14): the user's standing yes for
    /// this client (same name and program). Absent in older files: false.
    #[serde(default)]
    pub always_allow: bool,
}

/// Preferences › Agents › Bring Jnana to the front (phase 9 decision 9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BringToFront {
    /// When an agent needs the user: it asks to run, or asks a question.
    #[default]
    WhenNeeded,
    /// Also whenever an agent asks for it.
    WheneverAsked,
    Never,
}

impl BringToFront {
    pub const ALL: [BringToFront; 3] = [BringToFront::WhenNeeded, BringToFront::WheneverAsked, BringToFront::Never];

    pub fn label(self) -> &'static str {
        match self {
            BringToFront::WhenNeeded => "When an agent needs you",
            BringToFront::WheneverAsked => "Whenever an agent asks",
            BringToFront::Never => "Never",
        }
    }

    /// Whether to come to the front: `needed` when the user must act.
    pub fn allows(self, needed: bool) -> bool {
        match self {
            BringToFront::WhenNeeded => needed,
            BringToFront::WheneverAsked => true,
            BringToFront::Never => false,
        }
    }
}

/// Preferences › Agents.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentPrefs {
    /// Off by default: Jnana does not listen, and `jnana --mcp` tells the
    /// agent it is off.
    pub enabled: bool,
    pub access: AgentAccessByEnvironment,
    pub clients: Vec<AllowedClient>,
    /// When Jnana comes to the front for an agent (phase 9).
    pub bring_to_front: BringToFront,
    /// Connections set on their own, over their environment's access: the
    /// approval card's Always allow (issue #85). Never applies on
    /// Production.
    pub per_connection: std::collections::BTreeMap<uuid::Uuid, AgentAccess>,
    /// One agent session per connection (phase 14i): another agent session
    /// is refused (`connection_busy`) while one holds the connection. On by
    /// default.
    pub one_per_connection: bool,
    /// How many terminals one agent session may open on one connection
    /// (phase 14k). Read it through [`AgentPrefs::terminals_per_connection`],
    /// which keeps it within [`AgentPrefs::TERMINALS_PER_CONNECTION`].
    pub max_terminals_per_connection: u8,
}

impl Default for AgentPrefs {
    fn default() -> Self {
        Self {
            enabled: false,
            access: AgentAccessByEnvironment::default(),
            clients: Vec::new(),
            bring_to_front: BringToFront::default(),
            per_connection: Default::default(),
            one_per_connection: true,
            max_terminals_per_connection: 2,
        }
    }
}

impl AgentPrefs {
    /// The range [`AgentPrefs::max_terminals_per_connection`] is kept in.
    pub const TERMINALS_PER_CONNECTION: std::ops::RangeInclusive<u8> = 1..=5;

    /// The terminal cap per agent session and connection, clamped to
    /// [`AgentPrefs::TERMINALS_PER_CONNECTION`] (a hand-edited file may hold 0
    /// or 200).
    pub fn terminals_per_connection(&self) -> u8 {
        self.max_terminals_per_connection
            .clamp(*Self::TERMINALS_PER_CONNECTION.start(), *Self::TERMINALS_PER_CONNECTION.end())
    }

    /// The access agents have on `profile`.
    pub fn access_to(&self, profile: &ConnectionProfile) -> AgentAccess {
        let own = self.per_connection.get(&profile.id).copied().filter(|_| profile.environment != Some(Environment::Production));
        own.unwrap_or_else(|| self.access.get(profile.environment))
    }

    /// The allowed client with this name and path.
    pub fn client(&self, name: &str, path: &str) -> Option<&AllowedClient> {
        self.clients.iter().find(|c| c.name == name && c.path == path)
    }

    /// Whether the allowed client with exactly this name and program path
    /// is always allowed ("Always allow this agent"). False for a client
    /// not in the list, or one matching only by name.
    pub fn always_allows(&self, client_name: &str, program: &str) -> bool {
        self.client(client_name, program).is_some_and(|c| c.always_allow)
    }

    /// The session tag for an agent's terminal on `profile`; `None` when the
    /// agent has no access there.
    pub fn session_for(&self, name: &str, profile: &ConnectionProfile) -> Option<AgentSession> {
        let read_only = match self.access_to(profile) {
            AgentAccess::None => return None,
            AgentAccess::ReadOnly => true,
            AgentAccess::AskWrites | AgentAccess::ReadWrite => false,
        };
        let environment = profile.environment.map_or("connections with no environment set", |e| e.label()).to_string();
        let ask_writes = self.access_to(profile) == AgentAccess::AskWrites;
        Some(AgentSession { name: name.into(), read_only, ask_writes, environment })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Engine;

    #[test]
    fn production_is_closed_and_writes_need_a_writable_environment() {
        let prefs = AgentPrefs::default();
        assert!(!prefs.enabled, "off until the user turns it on");
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.environment = Some(Environment::Production);
        assert_eq!(prefs.session_for("Claude Code", &p), None);
        p.environment = Some(Environment::Staging);
        assert!(!prefs.session_for("Claude Code", &p).unwrap().read_only, "Staging asks before writes");
        let mut prefs = prefs;
        prefs.access.set(Some(Environment::Staging), AgentAccess::ReadOnly);
        let s = prefs.session_for("Claude Code", &p).unwrap();
        assert!(s.read_only);
        assert!(s.read_only_message().starts_with("Agents have read-only access on Staging. Claude Code was told the same."), "{}", s.read_only_message());
        p.environment = Some(Environment::Development);
        assert!(!prefs.session_for("Claude Code", &p).unwrap().read_only);
        p.environment = None;
        assert_eq!(AgentPrefs::default().access_to(&p), AgentAccess::AskWrites);
    }

    #[test]
    fn always_allow_is_per_connection_and_never_on_production() {
        let mut prefs = AgentPrefs::default();
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.environment = Some(Environment::Staging);
        prefs.per_connection.insert(p.id, AgentAccess::ReadWrite);
        assert_eq!(prefs.access_to(&p), AgentAccess::ReadWrite);
        p.environment = Some(Environment::Production);
        assert_eq!(prefs.access_to(&p), AgentAccess::None);
    }

    #[test]
    fn a_client_is_known_by_name_and_path() {
        let mut prefs = AgentPrefs::default();
        prefs.clients.push(AllowedClient {
            name: "Claude Code".into(),
            path: "/usr/local/bin/claude".into(),
            allowed_at: "2026-12-05T10:41:00Z".into(),
            last_seen: None,
            always_allow: false,
        });
        assert!(prefs.client("Claude Code", "/usr/local/bin/claude").is_some());
        assert!(prefs.client("Claude Code", "/tmp/claude").is_none(), "same name, other program");
    }

    #[test]
    fn always_allow_round_trips_and_matches_name_and_program() {
        let mut prefs = AgentPrefs::default();
        prefs.clients.push(AllowedClient {
            name: "Claude Code".into(),
            path: "/usr/local/bin/claude".into(),
            allowed_at: "2026-12-05T10:41:00Z".into(),
            last_seen: Some("2026-12-09T08:00:00Z".into()),
            always_allow: true,
        });
        prefs.clients.push(AllowedClient {
            name: "Cursor".into(),
            path: "/Applications/Cursor.app/Contents/MacOS/Cursor".into(),
            allowed_at: "2026-12-05T10:42:00Z".into(),
            last_seen: None,
            always_allow: false,
        });
        assert!(prefs.always_allows("Claude Code", "/usr/local/bin/claude"));
        assert!(!prefs.always_allows("Claude Code", "/tmp/claude"), "same name, other program");
        assert!(!prefs.always_allows("claude code", "/usr/local/bin/claude"), "the name must match exactly");
        assert!(!prefs.always_allows("Cursor", "/Applications/Cursor.app/Contents/MacOS/Cursor"), "allowed, not always");
        assert!(!prefs.always_allows("Unknown", ""));

        let json = serde_json::to_string(&prefs).unwrap();
        assert!(json.contains("\"always_allow\":true"), "{json}");
        let back: AgentPrefs = serde_json::from_str(&json).unwrap();
        assert_eq!(back, prefs);
        assert!(back.always_allows("Claude Code", "/usr/local/bin/claude"));
    }

    #[test]
    fn an_old_allowed_client_without_always_allow_reads_as_false() {
        let p: AgentPrefs = serde_json::from_str(
            r#"{"enabled": true, "clients": [{"name": "Claude Code", "path": "/usr/local/bin/claude", "allowed_at": "2026-12-05T10:41:00Z"}]}"#,
        )
        .unwrap();
        assert!(!p.clients[0].always_allow);
        assert!(!p.always_allows("Claude Code", "/usr/local/bin/claude"));
        assert!(p.client("Claude Code", "/usr/local/bin/claude").is_some(), "still allowed");
    }

    #[test]
    fn old_preferences_files_read_with_agents_off() {
        let p: crate::Preferences = serde_json::from_str(r#"{"row_limit": 500}"#).unwrap();
        assert_eq!(p.agents, AgentPrefs::default());
        let mut access = AgentAccessByEnvironment::default();
        access.set(Some(Environment::Production), AgentAccess::ReadOnly);
        assert_eq!(access.get(Some(Environment::Production)), AgentAccess::ReadOnly);
    }

    #[test]
    fn old_agent_preferences_get_one_agent_per_connection_and_two_terminals() {
        // A phase 13 file: agents on, no 14i/14k fields.
        let p: AgentPrefs = serde_json::from_str(r#"{"enabled": true, "clients": []}"#).unwrap();
        assert!(p.enabled);
        assert!(p.one_per_connection);
        assert_eq!(p.max_terminals_per_connection, 2);
        assert_eq!(p.terminals_per_connection(), 2);
        let p: crate::Preferences = serde_json::from_str(r#"{"agents": {"enabled": true}}"#).unwrap();
        assert!(p.agents.one_per_connection);
        assert_eq!(p.agents.terminals_per_connection(), 2);
    }

    #[test]
    fn the_terminal_cap_is_clamped_when_read() {
        let mut p = AgentPrefs::default();
        for (stored, read) in [(0, 1), (1, 1), (3, 3), (5, 5), (6, 5), (255, 5)] {
            p.max_terminals_per_connection = stored;
            assert_eq!(p.terminals_per_connection(), read, "stored {stored}");
        }
        let back: AgentPrefs = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(back, p, "the stored value round-trips unclamped");
    }
}
