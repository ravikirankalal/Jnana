//! What AI agents may do over MCP (docs/AGENTS.md): Preferences › Agents.
//! Pure data and rules; the app's `agents` module serves the socket, asks
//! the user and opens the agents' terminals.

pub mod code_runs;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::gate::Reason;
use crate::{AgentSession, ConnectionProfile, Engine, Environment};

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

/// What an agent's Always allow covers on one connection (phase 14,
/// canvas "agent-allow"): each kind on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AllowKind {
    /// UPDATE, INSERT, MERGE (and MySQL's REPLACE).
    Edits,
    /// DELETE, TRUNCATE.
    Deletes,
    /// CREATE, ALTER, DROP, RENAME of schema objects, and so the questions
    /// of those that commit by themselves. Not users, roles, the session or
    /// the system.
    Schema,
    /// The agent's own COMMIT.
    Commits,
}

impl AllowKind {
    pub const ALL: [AllowKind; 4] = [AllowKind::Edits, AllowKind::Deletes, AllowKind::Schema, AllowKind::Commits];

    /// The kind a statement belongs to; `None` for everything an Always
    /// allow never covers: reads, PL/SQL and DO blocks, procedure calls,
    /// GRANT/REVOKE, users and roles, session and system settings,
    /// ROLLBACK and other transaction control.
    pub fn of_statement(sql: &str, engine: Engine) -> Option<AllowKind> {
        let words = crate::sql::leading_keywords(sql, 4);
        let first = words.first().map(String::as_str)?;
        // CREATE OR REPLACE x / CREATE UNIQUE INDEX: the object word.
        let object = words.iter().skip(1).map(String::as_str).find(|w| !matches!(*w, "OR" | "REPLACE" | "UNIQUE" | "GLOBAL" | "TEMPORARY" | "TEMP" | "PUBLIC"));
        match first {
            "CREATE" | "ALTER" | "DROP" | "RENAME" => match object {
                Some("USER" | "ROLE" | "SESSION" | "SYSTEM" | "PROFILE" | "TABLESPACE" | "DATABASE" | "RESOURCE" | "AUDIT" | "POLICY") => None,
                _ => Some(AllowKind::Schema),
            },
            "TRUNCATE" => Some(AllowKind::Deletes),
            "COMMIT" => Some(AllowKind::Commits),
            "END" if engine == Engine::Postgres && words.len() <= 2 => Some(AllowKind::Commits),
            "REPLACE" if engine == Engine::MySql => Some(AllowKind::Edits),
            _ => match crate::sql::first_keyword(sql).as_str() {
                "INSERT" | "UPDATE" | "MERGE" => Some(AllowKind::Edits),
                "DELETE" => Some(AllowKind::Deletes),
                _ => None,
            },
        }
    }

    /// The one kind a whole input (one or more statements) belongs to, for
    /// the card's Always allow: plain reads in it are skipped, and so is
    /// transaction control that writes nothing (BEGIN, START TRANSACTION,
    /// SAVEPOINT, RELEASE, ROLLBACK, SET TRANSACTION; live QA C8: `begin;
    /// update …` got a card despite Always allow edits). COMMIT (and
    /// PostgreSQL's END) is a kind of its own, [`AllowKind::Commits`]; on
    /// Oracle BEGIN opens a PL/SQL block, which no kind covers. `None` when
    /// it has no write, mixes kinds, or holds a statement no kind covers
    /// (PL/SQL, DO, CALL, GRANT…).
    pub fn of_script(sql: &str, engine: Engine) -> Option<AllowKind> {
        let mut kind = None;
        for stmt in crate::sql::split_statements(sql, engine) {
            if crate::gate::is_plain_read(&stmt, engine) || Self::is_quiet_transaction_control(&stmt, engine) {
                continue;
            }
            let k = Self::of_statement(&stmt, engine)?;
            if kind.is_some_and(|seen| seen != k) {
                return None;
            }
            kind = Some(k);
        }
        kind
    }

    /// Transaction control that writes nothing and is no kind: everything
    /// the classifier calls transaction control except a commit.
    fn is_quiet_transaction_control(stmt: &str, engine: Engine) -> bool {
        crate::safety::classify(stmt, engine) == crate::safety::StatementClass::Transaction && Self::of_statement(stmt, engine) != Some(AllowKind::Commits)
    }

    /// The statements it covers, for tooltips and Preferences.
    pub fn verbs(self) -> &'static str {
        match self {
            AllowKind::Edits => "UPDATE, INSERT, MERGE",
            AllowKind::Deletes => "DELETE, TRUNCATE",
            AllowKind::Schema => "CREATE, ALTER, DROP",
            AllowKind::Commits => "COMMIT",
        }
    }

    /// Its word in "Always allow Claude Code's edits".
    pub fn word(self) -> &'static str {
        match self {
            AllowKind::Edits => "edits",
            AllowKind::Deletes => "deletes",
            AllowKind::Schema => "schema changes",
            AllowKind::Commits => "commits",
        }
    }
}

/// Jnana's questions an agent's always-allowed kind can also cover, each by
/// its own switch in Preferences › Agents (off by default; never offered on
/// the question card). Statements that commit by themselves need no switch:
/// their kind covers them (see [`AgentPrefs::question_covered`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CoveredQuestion {
    /// UPDATE / MERGE with no WHERE, by [`AllowKind::Edits`].
    EveryRowEdit,
    /// DELETE with no WHERE and TRUNCATE, by [`AllowKind::Deletes`].
    EveryRowDelete,
    /// DROP, by [`AllowKind::Schema`].
    Drop,
}

impl CoveredQuestion {
    pub const ALL: [CoveredQuestion; 3] = [CoveredQuestion::EveryRowEdit, CoveredQuestion::EveryRowDelete, CoveredQuestion::Drop];

    /// The switchable question a gate reason is; `None` for the others
    /// (an implicit commit is covered by its kind, ANALYZE never).
    pub fn of_reason(r: &Reason) -> Option<Self> {
        match r {
            Reason::UnboundedWrite { verb, .. } => match verb.as_str() {
                "UPDATE" | "MERGE" => Some(CoveredQuestion::EveryRowEdit),
                "DELETE" | "TRUNCATE" => Some(CoveredQuestion::EveryRowDelete),
                _ => None,
            },
            Reason::ImplicitCommit { .. } | Reason::AnalyzeRuns { .. } => None,
        }
    }

    /// The DROP question a statement raises (a DROP of a schema object).
    pub fn of_statement(sql: &str, engine: Engine) -> Option<Self> {
        let drop = crate::sql::leading_keywords(sql, 1).first().is_some_and(|w| w == "DROP");
        (drop && AllowKind::of_statement(sql, engine) == Some(AllowKind::Schema)).then_some(CoveredQuestion::Drop)
    }

    /// The kind that must be always allowed for its switch to count.
    pub fn kind(self) -> AllowKind {
        match self {
            CoveredQuestion::EveryRowEdit => AllowKind::Edits,
            CoveredQuestion::EveryRowDelete => AllowKind::Deletes,
            CoveredQuestion::Drop => AllowKind::Schema,
        }
    }
}

/// What one agent (by its client name, "Claude Code") is always allowed on
/// one connection. Values are when it was turned on (RFC 3339).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentAllow {
    pub agent: String,
    pub connection: uuid::Uuid,
    #[serde(default)]
    pub kinds: BTreeMap<AllowKind, String>,
    #[serde(default)]
    pub questions: BTreeMap<CoveredQuestion, String>,
}

/// What the user always allows themselves on a connection (Preferences ›
/// Agents › Yours). Never on Production.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum YourAllow {
    /// "Always allow my commits": the Commit bar commits without asking.
    Commits,
    /// Statements that commit by themselves (the implicit-commit question).
    ImplicitCommits,
    /// UPDATE / DELETE with no WHERE, TRUNCATE.
    EveryRowWrites,
    /// DROP.
    Drop,
}

impl YourAllow {
    pub const ALL: [YourAllow; 4] = [YourAllow::Commits, YourAllow::ImplicitCommits, YourAllow::EveryRowWrites, YourAllow::Drop];

    /// The gate reason it covers; `None` for ANALYZE (always asks).
    pub fn of_reason(r: &Reason) -> Option<Self> {
        match r {
            Reason::UnboundedWrite { .. } => Some(YourAllow::EveryRowWrites),
            Reason::ImplicitCommit { .. } => Some(YourAllow::ImplicitCommits),
            Reason::AnalyzeRuns { .. } => None,
        }
    }
}

/// What [`AgentPrefs::merge_connection`] changed, for its undo.
#[derive(Debug, Clone, PartialEq)]
pub struct MovedAgentPrefs {
    kept: uuid::Uuid,
    dropped: uuid::Uuid,
    /// The dropped id's access, and whether it became the kept id's.
    access: Option<AgentAccess>,
    access_moved: bool,
    /// The dropped id's Always allow entries, and the agents whose entry
    /// moved to the kept id.
    agent_allow: Vec<AgentAllow>,
    agent_allow_moved: Vec<String>,
    /// The dropped id's Yours, and whether it moved.
    your_allow: Option<BTreeMap<YourAllow, String>>,
    your_allow_moved: bool,
}

fn on_production(profile: &ConnectionProfile) -> bool {
    profile.environment == Some(Environment::Production)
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
    // `one_per_connection` (phase 14i) was retired in phase 17j: one agent
    // session per connection is always the rule. Files that still hold the
    // field load as before (unknown fields are ignored) and it is not
    // written again.
    /// How many terminals one agent session may open on one connection
    /// (phase 14k). Read it through [`AgentPrefs::terminals_per_connection`],
    /// which keeps it within [`AgentPrefs::TERMINALS_PER_CONNECTION`].
    pub max_terminals_per_connection: u8,
    /// Each agent's Always allow per connection (phase 14). Absent in older
    /// files: none.
    pub agent_allow: Vec<AgentAllow>,
    /// The user's own Always allow per connection (Yours), each with when it
    /// was turned on (RFC 3339).
    pub your_allow: BTreeMap<uuid::Uuid, BTreeMap<YourAllow, String>>,
    /// Code mode's limits (phase 17, decision 10): Preferences › Agents ›
    /// Code runs. Absent in older files: the defaults.
    pub code_runs: CodeRunLimits,
    /// Phase 20 (EP5): a macOS notification when an agent waits for the
    /// user while Jnana is in the background. On by default (older files
    /// without it: on).
    pub notify_waits: bool,
}

impl Default for AgentPrefs {
    fn default() -> Self {
        Self {
            enabled: false,
            access: AgentAccessByEnvironment::default(),
            clients: Vec::new(),
            bring_to_front: BringToFront::default(),
            per_connection: Default::default(),
            max_terminals_per_connection: 2,
            agent_allow: Vec::new(),
            your_allow: BTreeMap::new(),
            code_runs: CodeRunLimits::default(),
            notify_waits: true,
        }
    }
}

/// One of code mode's four limits (docs/PHASE17.md, "Limits").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CodeLimit {
    /// Seconds of JavaScript running, not counting waits for the database
    /// or the user.
    CodeTime,
    /// Minutes of the whole run while the agent is present, not counting
    /// waits for the user (decision 17).
    WholeRun,
    /// Megabytes of the run's JavaScript heap (a ceiling, not a reservation).
    Memory,
    /// Calls of `jnana.*`.
    Steps,
}

impl CodeLimit {
    pub const ALL: [CodeLimit; 4] = [CodeLimit::CodeTime, CodeLimit::WholeRun, CodeLimit::Memory, CodeLimit::Steps];

    /// Its value when not set.
    pub fn default_value(self) -> u32 {
        match self {
            CodeLimit::CodeTime => 30,
            CodeLimit::WholeRun => 30,
            CodeLimit::Memory => 64,
            CodeLimit::Steps => 200,
        }
    }

    /// The values a setting may take.
    pub fn range(self) -> std::ops::RangeInclusive<u32> {
        match self {
            CodeLimit::CodeTime => 1..=600,
            CodeLimit::WholeRun => 1..=480,
            CodeLimit::Memory => 16..=256,
            CodeLimit::Steps => 1..=2_000,
        }
    }

    /// The field's label in Preferences.
    pub fn label(self) -> &'static str {
        match self {
            CodeLimit::CodeTime => "Code time",
            CodeLimit::WholeRun => "Whole run",
            CodeLimit::Memory => "Memory",
            CodeLimit::Steps => "Steps",
        }
    }

    /// The unit after the field ("s", "min", "MB", "steps").
    pub fn unit(self) -> &'static str {
        match self {
            CodeLimit::CodeTime => "s",
            CodeLimit::WholeRun => "min",
            CodeLimit::Memory => "MB",
            CodeLimit::Steps => "steps",
        }
    }

    /// `value` if it is in range; else the red message under the field
    /// (decision 27): "Between 16 and 256 MB."
    pub fn check(self, value: u32) -> Result<u32, String> {
        let r = self.range();
        if r.contains(&value) {
            Ok(value)
        } else {
            Err(format!("Between {} and {} {}.", r.start(), r.end(), self.unit()))
        }
    }

    /// A typed value: a whole number in range.
    pub fn parse(self, text: &str) -> Result<u32, String> {
        match text.trim().parse::<u32>() {
            Ok(v) => self.check(v),
            Err(_) => {
                let r = self.range();
                Err(format!("A whole number between {} and {} {}.", r.start(), r.end(), self.unit()))
            }
        }
    }
}

/// Code mode's limits as saved (Preferences › Agents › Code runs). A run
/// takes the values in force when it starts. Read them through the getters,
/// which keep a hand-edited file's values in range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CodeRunLimits {
    pub code_time_secs: u32,
    pub whole_run_mins: u32,
    pub memory_mb: u32,
    pub steps: u32,
}

impl Default for CodeRunLimits {
    fn default() -> Self {
        Self {
            code_time_secs: CodeLimit::CodeTime.default_value(),
            whole_run_mins: CodeLimit::WholeRun.default_value(),
            memory_mb: CodeLimit::Memory.default_value(),
            steps: CodeLimit::Steps.default_value(),
        }
    }
}

impl CodeRunLimits {
    /// The saved value of `limit`, as stored.
    pub fn get(&self, limit: CodeLimit) -> u32 {
        match limit {
            CodeLimit::CodeTime => self.code_time_secs,
            CodeLimit::WholeRun => self.whole_run_mins,
            CodeLimit::Memory => self.memory_mb,
            CodeLimit::Steps => self.steps,
        }
    }

    /// The value in force: the saved one kept within the limit's range.
    pub fn effective(&self, limit: CodeLimit) -> u32 {
        let r = limit.range();
        self.get(limit).clamp(*r.start(), *r.end())
    }

    /// Sets `limit` when `value` is in range; else the message under the
    /// field, and nothing changes (decision 27).
    pub fn set(&mut self, limit: CodeLimit, value: u32) -> Result<(), String> {
        let v = limit.check(value)?;
        match limit {
            CodeLimit::CodeTime => self.code_time_secs = v,
            CodeLimit::WholeRun => self.whole_run_mins = v,
            CodeLimit::Memory => self.memory_mb = v,
            CodeLimit::Steps => self.steps = v,
        }
        Ok(())
    }

    /// Reset to default.
    pub fn reset(&mut self, limit: CodeLimit) {
        let _ = self.set(limit, limit.default_value());
    }

    pub fn code_time(&self) -> std::time::Duration {
        std::time::Duration::from_secs(self.effective(CodeLimit::CodeTime).into())
    }

    pub fn whole_run(&self) -> std::time::Duration {
        std::time::Duration::from_secs(u64::from(self.effective(CodeLimit::WholeRun)) * 60)
    }

    pub fn memory_bytes(&self) -> usize {
        self.effective(CodeLimit::Memory) as usize * 1024 * 1024
    }

    pub fn max_steps(&self) -> u32 {
        self.effective(CodeLimit::Steps)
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

    /// The access agents have on `profile`. A read-only connection (its
    /// Safety switch) caps it at read-only: no agent may write where the
    /// user can't, and the agent is told so up front, never offered a card
    /// for a write that would then be refused (Phase 18 QA, bugs 2 and 3).
    pub fn access_to(&self, profile: &ConnectionProfile) -> AgentAccess {
        let own = self.per_connection.get(&profile.id).copied().filter(|_| profile.environment != Some(Environment::Production));
        let access = own.unwrap_or_else(|| self.access.get(profile.environment));
        match access {
            AgentAccess::AskWrites | AgentAccess::ReadWrite if profile.read_only => AgentAccess::ReadOnly,
            other => other,
        }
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
        let capped = read_only && profile.read_only;
        let environment = if capped { crate::READ_ONLY_CONNECTION } else { profile.environment.map_or("connections with no environment set", |e| e.label()) }.to_string();
        let ask_writes = self.access_to(profile) == AgentAccess::AskWrites;
        Some(AgentSession { name: name.into(), read_only, ask_writes, environment })
    }

    /// What `agent` is always allowed on `connection` (for Preferences and
    /// the strip's chip); whatever the environment.
    pub fn agent_allows(&self, agent: &str, connection: uuid::Uuid) -> Option<&AgentAllow> {
        self.agent_allow.iter().find(|a| a.agent == agent && a.connection == connection)
    }

    /// Since when `agent`'s `kind` is always allowed on `profile`; `None`
    /// when it isn't, and always on Production.
    pub fn allowed(&self, agent: &str, profile: &ConnectionProfile, kind: AllowKind) -> Option<&str> {
        if on_production(profile) {
            return None;
        }
        self.agent_allows(agent, profile.id)?.kinds.get(&kind).map(String::as_str)
    }

    /// Whether `q`'s switch is on for `agent` on `profile` and its kind is
    /// always allowed. Never on Production.
    pub fn covers(&self, agent: &str, profile: &ConnectionProfile, q: CoveredQuestion) -> bool {
        self.allowed(agent, profile, q.kind()).is_some()
            && self.agent_allows(agent, profile.id).is_some_and(|a| a.questions.contains_key(&q))
    }

    /// Whether Jnana's question `reason` is covered for `agent` on
    /// `profile`, so its statement runs without asking:
    /// - no WHERE / TRUNCATE: its switch and its kind are on;
    /// - commits by itself: the statement's own kind (schema changes; a
    ///   TRUNCATE's deletes) is always allowed, no switch;
    /// - ANALYZE that runs: never.
    ///
    /// Never on Production. The caller still asks for what no setting
    /// covers: PL/SQL, DO blocks and procedure calls, a transaction that
    /// holds the user's writes, the close/reconnect guard.
    pub fn question_covered(&self, agent: &str, profile: &ConnectionProfile, reason: &Reason) -> bool {
        match reason {
            Reason::ImplicitCommit { verb, engine } => {
                matches!(AllowKind::of_statement(verb, *engine), Some(k @ (AllowKind::Schema | AllowKind::Deletes)) if self.allowed(agent, profile, k).is_some())
            }
            _ => CoveredQuestion::of_reason(reason).is_some_and(|q| self.covers(agent, profile, q)),
        }
    }

    /// Whether every reason of a confirmation is covered for `agent` on
    /// `profile` ([`AgentPrefs::question_covered`]); false when any one
    /// still asks, and for no reasons at all.
    pub fn all_covered(&self, agent: &str, profile: &ConnectionProfile, reasons: &[Reason]) -> bool {
        !reasons.is_empty() && reasons.iter().all(|r| self.question_covered(agent, profile, r))
    }

    /// [`AgentPrefs::all_covered`] for the user's own statement (Yours).
    pub fn you_all_covered(&self, profile: &ConnectionProfile, reasons: &[Reason]) -> bool {
        !reasons.is_empty() && reasons.iter().all(|r| self.you_covered(profile, r))
    }

    /// Turns `agent`'s `kind` on or off on `connection` (`now`: RFC 3339).
    /// Off also turns that kind's question switches off.
    pub fn set_allowed(&mut self, agent: &str, connection: uuid::Uuid, kind: AllowKind, on: bool, now: &str) {
        let i = match self.agent_allow.iter().position(|a| a.agent == agent && a.connection == connection) {
            Some(i) => i,
            None if on => {
                self.agent_allow.push(AgentAllow { agent: agent.into(), connection, kinds: BTreeMap::new(), questions: BTreeMap::new() });
                self.agent_allow.len() - 1
            }
            None => return,
        };
        let a = &mut self.agent_allow[i];
        if on {
            a.kinds.entry(kind).or_insert_with(|| now.to_string());
        } else {
            a.kinds.remove(&kind);
            a.questions.retain(|q, _| q.kind() != kind);
        }
        if a.kinds.is_empty() && a.questions.is_empty() {
            self.agent_allow.remove(i);
        }
    }

    /// Turns a question switch on or off. Refused (false, nothing changes)
    /// turning it on while its kind is off.
    pub fn set_question(&mut self, agent: &str, connection: uuid::Uuid, q: CoveredQuestion, on: bool, now: &str) -> bool {
        let Some(a) = self.agent_allow.iter_mut().find(|a| a.agent == agent && a.connection == connection) else {
            return !on;
        };
        if on {
            if !a.kinds.contains_key(&q.kind()) {
                return false;
            }
            a.questions.entry(q).or_insert_with(|| now.to_string());
        } else {
            a.questions.remove(&q);
        }
        true
    }

    /// Takes back everything `agent` is always allowed on `connection`.
    pub fn take_back_all(&mut self, agent: &str, connection: uuid::Uuid) {
        self.agent_allow.retain(|a| !(a.agent == agent && a.connection == connection));
    }

    /// Since when the user always allows themselves `what` on `profile`;
    /// `None` when not, and always on Production.
    pub fn you_allowed(&self, profile: &ConnectionProfile, what: YourAllow) -> Option<&str> {
        if on_production(profile) {
            return None;
        }
        self.your_allow.get(&profile.id)?.get(&what).map(String::as_str)
    }

    /// Whether Jnana's question `reason` on the user's own statement is
    /// covered by Yours on `profile` (no WHERE / TRUNCATE by every-row
    /// writes, commits by itself by statements that commit by themselves).
    /// Never ANALYZE, never on Production.
    pub fn you_covered(&self, profile: &ConnectionProfile, reason: &Reason) -> bool {
        YourAllow::of_reason(reason).is_some_and(|w| self.you_allowed(profile, w).is_some())
    }

    /// A connection merge (phase 15a): `dropped` went into `kept`. The kept
    /// id keeps its own per-connection access; the dropped id's is used only
    /// when `use_dropped` (the user chose it in the merge sheet) and the kept
    /// id has none. The same rule moves the dropped id's Always allow (each
    /// agent's, and Yours). On Production nothing moves: Always allow never
    /// applies there (phase 14). The dropped id's entries are removed either
    /// way and kept in the result for [`AgentPrefs::undo_merge_connection`].
    pub fn merge_connection(&mut self, kept: &ConnectionProfile, dropped: uuid::Uuid, use_dropped: bool) -> MovedAgentPrefs {
        let to = kept.id;
        let moves = use_dropped && !on_production(kept) && dropped != to;
        let mut moved = MovedAgentPrefs {
            kept: to,
            dropped,
            access: self.per_connection.remove(&dropped),
            access_moved: false,
            agent_allow: Vec::new(),
            agent_allow_moved: Vec::new(),
            your_allow: self.your_allow.remove(&dropped),
            your_allow_moved: false,
        };
        if dropped == to {
            return moved;
        }
        if moves && let Some(a) = moved.access.filter(|_| !self.per_connection.contains_key(&to)) {
            self.per_connection.insert(to, a);
            moved.access_moved = true;
        }
        let (theirs, rest): (Vec<AgentAllow>, Vec<AgentAllow>) =
            std::mem::take(&mut self.agent_allow).into_iter().partition(|a| a.connection == dropped);
        self.agent_allow = rest;
        for a in theirs {
            if moves && self.agent_allows(&a.agent, to).is_none() {
                self.agent_allow.push(AgentAllow { connection: to, ..a.clone() });
                moved.agent_allow_moved.push(a.agent.clone());
            }
            moved.agent_allow.push(a);
        }
        if moves && let Some(y) = moved.your_allow.clone().filter(|_| !self.your_allow.contains_key(&to)) {
            self.your_allow.insert(to, y);
            moved.your_allow_moved = true;
        }
        moved
    }

    /// Undo of [`AgentPrefs::merge_connection`]: what moved to the kept id
    /// leaves it, and the dropped id's entries are back.
    pub fn undo_merge_connection(&mut self, moved: &MovedAgentPrefs) {
        let (to, dropped) = (moved.kept, moved.dropped);
        if moved.access_moved {
            self.per_connection.remove(&to);
        }
        if let Some(a) = moved.access {
            self.per_connection.insert(dropped, a);
        }
        self.agent_allow.retain(|a| !(a.connection == to && moved.agent_allow_moved.contains(&a.agent)));
        for a in &moved.agent_allow {
            if self.agent_allows(&a.agent, dropped).is_none() {
                self.agent_allow.push(a.clone());
            }
        }
        if moved.your_allow_moved {
            self.your_allow.remove(&to);
        }
        if let Some(y) = &moved.your_allow {
            self.your_allow.insert(dropped, y.clone());
        }
    }

    /// Turns one of Yours on or off on `connection` (`now`: RFC 3339).
    pub fn set_you_allowed(&mut self, connection: uuid::Uuid, what: YourAllow, on: bool, now: &str) {
        if on {
            self.your_allow.entry(connection).or_default().entry(what).or_insert_with(|| now.to_string());
        } else if let Some(m) = self.your_allow.get_mut(&connection) {
            m.remove(&what);
            if m.is_empty() {
                self.your_allow.remove(&connection);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Engine;

    /// Phase 20 (EP5): "Notify me when an agent waits for me" is on by
    /// default, also for a file saved before it existed.
    #[test]
    fn wait_notifications_are_on_by_default() {
        assert!(AgentPrefs::default().notify_waits);
        let old: AgentPrefs = serde_json::from_str(r#"{"enabled":true}"#).expect("an older file loads");
        assert!(old.notify_waits && old.enabled);
        let off: AgentPrefs = serde_json::from_str(r#"{"notify_waits":false}"#).expect("loads");
        assert!(!off.notify_waits);
    }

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
    fn a_read_only_connection_caps_agents_at_read_only() {
        let mut prefs = AgentPrefs::default();
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.environment = Some(Environment::Local);
        prefs.access.set(Some(Environment::Local), AgentAccess::ReadWrite);
        p.read_only = true;
        assert_eq!(prefs.access_to(&p), AgentAccess::ReadOnly);
        let s = prefs.session_for("Claude Code", &p).unwrap();
        assert!(s.read_only && !s.ask_writes);
        assert!(s.read_only_message().starts_with("This connection is read-only, so agents may only read here."), "{}", s.read_only_message());
        prefs.access.set(Some(Environment::Local), AgentAccess::AskWrites);
        assert_eq!(prefs.access_to(&p), AgentAccess::ReadOnly);
        prefs.access.set(Some(Environment::Local), AgentAccess::None);
        assert_eq!(prefs.access_to(&p), AgentAccess::None, "never raised");
        p.read_only = false;
        prefs.access.set(Some(Environment::Local), AgentAccess::ReadWrite);
        assert_eq!(prefs.access_to(&p), AgentAccess::ReadWrite);
        assert!(!prefs.session_for("Claude Code", &p).unwrap().read_only);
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
        assert_eq!(p.max_terminals_per_connection, 2);
        assert_eq!(p.terminals_per_connection(), 2);
        assert_eq!(p.code_runs, CodeRunLimits::default());
        let p: crate::Preferences = serde_json::from_str(r#"{"agents": {"enabled": true}}"#).unwrap();
        assert_eq!(p.agents.terminals_per_connection(), 2);
    }

    #[test]
    fn a_file_with_the_retired_one_per_connection_still_loads_and_drops_it() {
        // Phase 14i files hold the switch, on or off; 17j retired it.
        for on in [true, false] {
            let json = format!(r#"{{"enabled": true, "one_per_connection": {on}, "max_terminals_per_connection": 3}}"#);
            let p: AgentPrefs = serde_json::from_str(&json).unwrap();
            assert!(p.enabled);
            assert_eq!(p.max_terminals_per_connection, 3);
            let back = serde_json::to_string(&p).unwrap();
            assert!(!back.contains("one_per_connection"), "{back}");
        }
    }

    #[test]
    fn code_run_limits_have_defaults_ranges_and_messages() {
        let l = CodeRunLimits::default();
        assert_eq!((l.code_time_secs, l.whole_run_mins, l.memory_mb, l.steps), (30, 30, 64, 200));
        assert_eq!(l.code_time(), std::time::Duration::from_secs(30));
        assert_eq!(l.whole_run(), std::time::Duration::from_secs(30 * 60));
        assert_eq!(l.memory_bytes(), 64 * 1024 * 1024);
        assert_eq!(l.max_steps(), 200);
        assert_eq!(CodeLimit::Memory.range(), 16..=256);

        let mut l = CodeRunLimits::default();
        assert_eq!(l.set(CodeLimit::Memory, 8), Err("Between 16 and 256 MB.".to_string()));
        assert_eq!(l.memory_mb, 64, "an out-of-range value is not saved");
        assert_eq!(l.set(CodeLimit::Memory, 128), Ok(()));
        assert_eq!(l.memory_mb, 128);
        assert_eq!(CodeLimit::Steps.parse(" 50 "), Ok(50));
        assert!(CodeLimit::Steps.parse("lots").is_err());
        assert!(CodeLimit::CodeTime.parse("0").is_err());
        l.reset(CodeLimit::Memory);
        assert_eq!(l.memory_mb, 64);
        for limit in CodeLimit::ALL {
            assert!(limit.range().contains(&limit.default_value()), "{limit:?}");
        }

        // A hand-edited file: kept as written, used within range.
        let p: AgentPrefs = serde_json::from_str(r#"{"code_runs": {"memory_mb": 4096, "steps": 0}}"#).unwrap();
        assert_eq!(p.code_runs.memory_mb, 4096);
        assert_eq!(p.code_runs.effective(CodeLimit::Memory), 256);
        assert_eq!(p.code_runs.max_steps(), 1);
        assert_eq!(p.code_runs.code_time_secs, 30, "missing fields take their defaults");
        let back: AgentPrefs = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
        assert_eq!(back, p);
    }

    fn on(env: Option<Environment>) -> ConnectionProfile {
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.environment = env;
        p
    }

    const NOW: &str = "2026-12-09T10:00:00Z";

    #[test]
    fn statements_get_their_kind_and_blocks_get_none() {
        let k = |s: &str, e: Engine| AllowKind::of_statement(s, e);
        let pg = Engine::Postgres;
        assert_eq!(k("UPDATE t SET v = 1 WHERE id = 2", pg), Some(AllowKind::Edits));
        assert_eq!(k("insert into t values (1)", pg), Some(AllowKind::Edits));
        assert_eq!(k("MERGE INTO t USING s ON (t.id = s.id) WHEN MATCHED THEN UPDATE SET v = 1", Engine::Oracle), Some(AllowKind::Edits));
        assert_eq!(k("WITH x AS (SELECT 1) DELETE FROM t", pg), Some(AllowKind::Deletes));
        assert_eq!(k("TRUNCATE TABLE t", pg), Some(AllowKind::Deletes));
        assert_eq!(k("CREATE OR REPLACE VIEW v AS SELECT 1", pg), Some(AllowKind::Schema));
        assert_eq!(k("create unique index i on t (v)", pg), Some(AllowKind::Schema));
        assert_eq!(k("DROP TABLE t", pg), Some(AllowKind::Schema));
        assert_eq!(k("COMMIT", pg), Some(AllowKind::Commits));
        assert_eq!(k("END", pg), Some(AllowKind::Commits));
        assert_eq!(k("REPLACE INTO t VALUES (1)", Engine::MySql), Some(AllowKind::Edits));
        for never in ["SELECT 1", "BEGIN UPDATE t SET v = 1; END;", "DO $$ BEGIN NULL; END $$", "CALL p()", "GRANT SELECT ON t TO u", "CREATE USER u", "DROP USER u", "ALTER SESSION SET x = 1", "ROLLBACK", "DROP DATABASE shop"] {
            assert_eq!(k(never, if never.starts_with("ALTER SESSION") || never.starts_with("BEGIN") { Engine::Oracle } else { pg }), None, "{never}");
        }
        assert_eq!(AllowKind::of_script("UPDATE t SET v = 1;\nSELECT * FROM t;\nINSERT INTO t VALUES (2)", pg), Some(AllowKind::Edits));
        assert_eq!(AllowKind::of_script("UPDATE t SET v = 1;\nDELETE FROM t WHERE id = 1", pg), None, "mixed kinds");
        assert_eq!(AllowKind::of_script("SELECT 1", pg), None, "no write");
        assert_eq!(AllowKind::of_script("UPDATE t SET v = 1;\nCALL p()", pg), None, "a call always asks");
        assert_eq!(CoveredQuestion::of_statement("DROP TABLE t", pg), Some(CoveredQuestion::Drop));
        assert_eq!(CoveredQuestion::of_statement("DROP USER u", pg), None);
        assert_eq!(CoveredQuestion::of_statement("ALTER TABLE t DROP COLUMN c", pg), None);
    }

    /// Live QA C8: `begin; update …` showed a card despite Always allow
    /// edits, and its card (labelled Edit) offered no Always allow.
    #[test]
    fn transaction_control_that_writes_nothing_keeps_the_scripts_kind() {
        let s = |sql: &str, e: Engine| AllowKind::of_script(sql, e);
        let (pg, my, ora) = (Engine::Postgres, Engine::MySql, Engine::Oracle);
        assert_eq!(s("begin; update jnana_tt set amount = amount + 1 where id = 1;", pg), Some(AllowKind::Edits));
        assert_eq!(s("BEGIN TRANSACTION;\nUPDATE t SET v = 1 WHERE id = 1", pg), Some(AllowKind::Edits));
        assert_eq!(s("START TRANSACTION;\nINSERT INTO t VALUES (1)", my), Some(AllowKind::Edits));
        assert_eq!(s("SAVEPOINT a;\nDELETE FROM t WHERE id = 1;\nRELEASE SAVEPOINT a", pg), Some(AllowKind::Deletes));
        assert_eq!(s("BEGIN;\nUPDATE t SET v = 1 WHERE id = 1;\nROLLBACK TO SAVEPOINT a", pg), Some(AllowKind::Edits));
        assert_eq!(s("BEGIN;\nCREATE TABLE x (id int)", pg), Some(AllowKind::Schema));
        // Transaction control alone is no write.
        assert_eq!(s("BEGIN", pg), None);
        assert_eq!(s("ROLLBACK", pg), None);
        // COMMIT stays a kind of its own: with an edit it is two kinds.
        assert_eq!(s("COMMIT", pg), Some(AllowKind::Commits));
        assert_eq!(s("END", pg), Some(AllowKind::Commits));
        assert_eq!(s("BEGIN;\nCOMMIT", pg), Some(AllowKind::Commits));
        assert_eq!(s("begin; update t set v = 1 where id = 1; commit;", pg), None, "edits and a commit are two kinds");
        // On Oracle BEGIN opens a PL/SQL block: no kind.
        assert_eq!(s("BEGIN UPDATE t SET v = 1; END;", ora), None);
        // ROLLBACK and BEGIN are still no kind of their own.
        assert_eq!(AllowKind::of_statement("BEGIN", pg), None);
        assert_eq!(AllowKind::of_statement("SAVEPOINT a", pg), None);
    }

    #[test]
    fn production_never_allows_and_off_turns_its_questions_off() {
        let mut prefs = AgentPrefs::default();
        let p = on(Some(Environment::Staging));
        let every_row_update = Reason::UnboundedWrite { verb: "UPDATE".into(), table: Some("t".into()) };
        assert!(!prefs.set_question("Claude Code", p.id, CoveredQuestion::EveryRowEdit, true, NOW), "refused while edits are off");
        prefs.set_allowed("Claude Code", p.id, AllowKind::Edits, true, NOW);
        assert_eq!(prefs.allowed("Claude Code", &p, AllowKind::Edits), Some(NOW));
        assert_eq!(prefs.allowed("Cursor", &p, AllowKind::Edits), None, "per agent");
        assert!(!prefs.question_covered("Claude Code", &p, &every_row_update), "its switch is off");
        assert!(prefs.set_question("Claude Code", p.id, CoveredQuestion::EveryRowEdit, true, NOW));
        assert!(prefs.question_covered("Claude Code", &p, &every_row_update));
        assert!(prefs.all_covered("Claude Code", &p, std::slice::from_ref(&every_row_update)));
        let analyze = Reason::AnalyzeRuns { verb: "UPDATE".into() };
        assert!(!prefs.all_covered("Claude Code", &p, &[every_row_update.clone(), analyze]), "ANALYZE always asks");
        assert!(!prefs.all_covered("Claude Code", &p, &[]));

        // Schema covers its statements' implicit commits, without a switch.
        let alter = Reason::ImplicitCommit { verb: "ALTER TABLE".into(), engine: Engine::MySql };
        assert!(!prefs.question_covered("Claude Code", &p, &alter));
        prefs.set_allowed("Claude Code", p.id, AllowKind::Schema, true, NOW);
        assert!(prefs.question_covered("Claude Code", &p, &alter));
        let lock = Reason::ImplicitCommit { verb: "LOCK TABLES".into(), engine: Engine::MySql };
        assert!(!prefs.question_covered("Claude Code", &p, &lock), "not a schema change");

        let mut prod = p.clone();
        prod.environment = Some(Environment::Production);
        assert_eq!(prefs.allowed("Claude Code", &prod, AllowKind::Edits), None);
        assert!(!prefs.question_covered("Claude Code", &prod, &every_row_update));
        assert!(!prefs.question_covered("Claude Code", &prod, &alter));

        prefs.set_allowed("Claude Code", p.id, AllowKind::Edits, false, NOW);
        assert!(!prefs.agent_allows("Claude Code", p.id).unwrap().questions.contains_key(&CoveredQuestion::EveryRowEdit), "off turns its question off");
        prefs.set_allowed("Claude Code", p.id, AllowKind::Edits, true, "later");
        assert!(!prefs.question_covered("Claude Code", &p, &every_row_update), "back on, its switch stays off");
        prefs.take_back_all("Claude Code", p.id);
        assert!(prefs.agent_allow.is_empty());
    }

    #[test]
    fn yours_is_per_connection_and_never_on_production() {
        let mut prefs = AgentPrefs::default();
        let p = on(None);
        prefs.set_you_allowed(p.id, YourAllow::Commits, true, NOW);
        prefs.set_you_allowed(p.id, YourAllow::EveryRowWrites, true, NOW);
        assert_eq!(prefs.you_allowed(&p, YourAllow::Commits), Some(NOW));
        assert_eq!(prefs.you_allowed(&on(None), YourAllow::Commits), None, "another connection");
        let truncate = Reason::UnboundedWrite { verb: "TRUNCATE".into(), table: None };
        assert!(prefs.you_covered(&p, &truncate));
        assert!(!prefs.you_covered(&p, &Reason::ImplicitCommit { verb: "DROP TABLE".into(), engine: Engine::Oracle }));
        assert_eq!(prefs.allowed("Claude Code", &p, AllowKind::Commits), None, "yours never covers an agent");
        let mut prod = p.clone();
        prod.environment = Some(Environment::Production);
        assert_eq!(prefs.you_allowed(&prod, YourAllow::Commits), None);
        assert!(!prefs.you_all_covered(&prod, &[truncate]));
        prefs.set_you_allowed(p.id, YourAllow::Commits, false, NOW);
        prefs.set_you_allowed(p.id, YourAllow::EveryRowWrites, false, NOW);
        assert!(prefs.your_allow.is_empty());
    }

    #[test]
    fn a_merge_keeps_the_kept_access_and_never_moves_onto_production() {
        let kept = on(Some(Environment::Staging));
        let dropped = uuid::Uuid::new_v4();
        let mut prefs = AgentPrefs::default();
        prefs.per_connection.insert(dropped, AgentAccess::ReadWrite);
        prefs.set_allowed("Claude Code", dropped, AllowKind::Edits, true, NOW);
        prefs.set_you_allowed(dropped, YourAllow::Commits, true, NOW);
        let before = prefs.clone();

        // Not chosen in the sheet: the dropped entries go, nothing moves.
        let m = prefs.merge_connection(&kept, dropped, false);
        assert_eq!(prefs.access_to(&kept), AgentAccess::AskWrites, "the environment's default");
        assert!(prefs.agent_allow.is_empty() && prefs.your_allow.is_empty() && prefs.per_connection.is_empty());
        prefs.undo_merge_connection(&m);
        assert_eq!(prefs, before);

        // Chosen, and the kept id has none: it moves.
        let m = prefs.merge_connection(&kept, dropped, true);
        assert_eq!(prefs.access_to(&kept), AgentAccess::ReadWrite);
        assert_eq!(prefs.allowed("Claude Code", &kept, AllowKind::Edits), Some(NOW));
        assert_eq!(prefs.you_allowed(&kept, YourAllow::Commits), Some(NOW));
        prefs.undo_merge_connection(&m);
        assert_eq!(prefs, before);

        // The kept id's own entry wins.
        prefs.per_connection.insert(kept.id, AgentAccess::ReadOnly);
        let m = prefs.merge_connection(&kept, dropped, true);
        assert_eq!(prefs.access_to(&kept), AgentAccess::ReadOnly);
        prefs.undo_merge_connection(&m);
        prefs.per_connection.remove(&kept.id);
        assert_eq!(prefs, before);

        // Production: nothing moves.
        let mut prod = kept.clone();
        prod.environment = Some(Environment::Production);
        let m = prefs.merge_connection(&prod, dropped, true);
        assert!(!prefs.per_connection.contains_key(&prod.id));
        assert!(prefs.agent_allow.is_empty() && prefs.your_allow.is_empty());
        prefs.undo_merge_connection(&m);
        assert_eq!(prefs, before);
    }

    #[test]
    fn always_allow_round_trips_and_old_files_have_none() {
        let mut prefs = AgentPrefs::default();
        let p = on(Some(Environment::Local));
        prefs.set_allowed("Claude Code", p.id, AllowKind::Deletes, true, NOW);
        prefs.set_question("Claude Code", p.id, CoveredQuestion::EveryRowDelete, true, NOW);
        prefs.set_you_allowed(p.id, YourAllow::Drop, true, NOW);
        let json = serde_json::to_string(&prefs).unwrap();
        assert!(json.contains("\"deletes\"") && json.contains("\"every_row_delete\"") && json.contains("\"drop\""), "{json}");
        let back: AgentPrefs = serde_json::from_str(&json).unwrap();
        assert_eq!(back, prefs);
        let old: AgentPrefs = serde_json::from_str(r#"{"enabled": true, "per_connection": {}}"#).unwrap();
        assert!(old.agent_allow.is_empty() && old.your_allow.is_empty());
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
