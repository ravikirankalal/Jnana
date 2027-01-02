//! Who last worked in a terminal (phase 14l, 14j): saved with the tab, given
//! back when its connection reopens. A reopened agent's terminal is the
//! user's ordinary terminal that remembers the agent ("Claude Code · not
//! connected", canvas AgentStrip) until the agent takes it back or the user
//! releases it. Also the one faint line saying an open transaction was rolled
//! back while the terminal was away.

/// Who last worked in this terminal, to save with the tab and give back on
/// reopen.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LastAgent {
    /// The client's name as it gave it ("Claude Code").
    pub name: String,
    /// The agent's session token (14j), opaque here; `None` until 14j
    /// issues one.
    pub session: Option<String>,
    /// Its registered name ("Qa21Bot", 17i), saved with the tab so a
    /// restored terminal says who it was ("Qa21Bot · not connected"), not
    /// the program. `None`: not registered, or saved before it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<String>,
}

impl LastAgent {
    /// The name the strip shows: the registered one, else the program's.
    pub fn shown_name(&self) -> &str {
        self.display.as_deref().filter(|d| !d.is_empty()).unwrap_or(&self.name)
    }
}

/// Why a terminal's open transaction ended without the user's Roll back:
/// while it was away, or (`Automatically`) under the user's eyes, by Jnana
/// or the server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RolledBackWhen {
    ConnectionClosed,
    JnanaQuit,
    /// Rolled back while open, for this cause (never `User`): the auto
    /// rollback time ran out, the session ended, the server rolled it back,
    /// or a statement in it failed. The agent's answer says
    /// `transaction_lost`.
    Automatically(jnana_db::RollbackCause),
}

/// The faint line after the last block: "Rolled back when the connection
/// closed", with the writes it undid when there were any.
pub(crate) fn rolled_back_text(when: RolledBackWhen, writes: usize) -> String {
    let base = match when {
        RolledBackWhen::ConnectionClosed => "Rolled back when the connection closed",
        RolledBackWhen::JnanaQuit => "Rolled back when Jnana quit",
        RolledBackWhen::Automatically(cause) => return auto_rolled_back_text(cause, writes, 0, None, "", "The connection dropped"),
    };
    match writes {
        0 => base.to_string(),
        1 => format!("{base} (1 write)"),
        n => format!("{base} ({n} writes)"),
    }
}

/// The line where the Commit bar was, when the transaction was rolled back
/// without the user: "Rolled back automatically · left open 5 minutes · 1
/// row change undone · 15:58". `limit`: the auto-rollback time (Timeout).
/// A lost session sent nothing: it reads "The connection dropped; the server
/// undoes the transaction · …" (the server may hold it, and its locks, until
/// it notices), `cut` being what ended the session
/// ([`jnana_db::commit_cut_by`]).
pub(crate) fn auto_rolled_back_text(cause: jnana_db::RollbackCause, writes: usize, rows: u64, limit: Option<std::time::Duration>, at: &str, cut: &str) -> String {
    let undone = match (rows, writes) {
        (0, 0) => None,
        (0, w) => Some(format!("{} undone", plural(w as u64, "write"))),
        (r, _) => Some(format!("{} undone", plural(r, "row change"))),
    };
    let at = Some(at.to_string()).filter(|a| !a.is_empty());
    let lead = match cause {
        jnana_db::RollbackCause::SessionLost => vec![format!("{cut}; the server undoes the transaction")],
        _ => vec!["Rolled back automatically".to_string(), auto_rollback_why(cause, limit)],
    };
    lead.into_iter().chain(undone).chain(at).collect::<Vec<_>>().join(" · ")
}

/// Why Jnana (or the server) rolled a transaction back: "left open 5
/// minutes", "the connection's session ended"…
pub(crate) fn auto_rollback_why(cause: jnana_db::RollbackCause, limit: Option<std::time::Duration>) -> String {
    use jnana_db::RollbackCause as C;
    match cause {
        C::Timeout => match limit.map(|d| d.as_secs()) {
            Some(s) if s >= 60 && s % 60 == 0 => format!("left open {}", plural(s / 60, "minute")),
            Some(s) if s > 0 => format!("left open {}", plural(s, "second")),
            _ => "left open too long".to_string(),
        },
        C::SessionLost => "the connection's session ended".to_string(),
        C::Server => "the server rolled it back".to_string(),
        C::Failed => "a statement in it failed".to_string(),
        C::User => "you rolled it back".to_string(),
        C::Agent => "the agent rolled it back".to_string(),
    }
}

fn plural(n: u64, word: &str) -> String {
    if n == 1 { format!("1 {word}") } else { format!("{n} {word}s") }
}

/// What the agent strip says (canvas AgentStrip): the lead in the
/// foreground, the rest after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StripCopy {
    pub lead: String,
    pub rest: String,
    /// Not connected: the hollow ring, the chrome background, the rest muted
    /// and no access label.
    pub gone: bool,
}

pub(crate) fn strip_copy(name: &str, connected: bool) -> StripCopy {
    if connected {
        StripCopy { lead: format!("{name} is working in this tab. "), rest: "Watch it here, and type at your prompt too.".into(), gone: false }
    } else {
        StripCopy {
            lead: format!("{name} · not connected. "),
            rest: format!("Its blocks stay here. Use this terminal as usual; {name} takes it back if it returns."),
            gone: true,
        }
    }
}

/// The strip after the user pressed Esc on the agent's open (Run 12e,
/// item 2): the agent isn't working here, it says why and what reopens it.
/// Muted, as the not-connected copy.
pub(crate) fn strip_stopped_copy(name: &str, connection: &str) -> StripCopy {
    StripCopy {
        lead: format!("{name} · its open was stopped. "),
        rest: format!("You pressed Esc before {connection} connected; Try again opens it."),
        gone: true,
    }
}

/// A rolled-back note, drawn after block `after` (`None`: before the first).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RolledBack {
    pub after: Option<u64>,
    pub when: RolledBackWhen,
    pub writes: usize,
    /// The row changes it undid (known for `Automatically`, else 0).
    pub rows: u64,
    /// When ("15:58"), for `Automatically`.
    pub at: Option<String>,
    pub text: String,
}

/// What a run does with the terminal's open session, given the agent's
/// access (14j). An agent's access reaches the database only through the
/// session it was opened for, so an agent that took back a terminal whose
/// session the user already opened must never run in that session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AgentAttach {
    /// The session carries what this run needs: run in it.
    Use,
    /// The agent runs, and the session wasn't opened for it with its
    /// access: close it and open one for the agent first.
    Reopen,
    /// As `Reopen`, but a transaction is open there, and reopening would
    /// roll it back: refuse the agent's run.
    Refuse,
}

/// Whether `session_agent` (what the session was opened for) carries
/// `agent`'s access: the same agent, with the same read-only access.
pub(crate) fn carries_access(session_agent: Option<&jnana_db::AgentSession>, agent: &jnana_db::AgentSession) -> bool {
    session_agent.is_some_and(|s| s.name == agent.name && s.read_only == agent.read_only)
}

/// For a run on an open session: `agent` is the terminal's agent now,
/// `agent_runs` whether this run is the agent's.
pub(crate) fn agent_attach(session_agent: Option<&jnana_db::AgentSession>, agent: Option<&jnana_db::AgentSession>, agent_runs: bool, in_txn: bool) -> AgentAttach {
    match agent {
        Some(agent) if agent_runs && !carries_access(session_agent, agent) => {
            if in_txn {
                AgentAttach::Refuse
            } else {
                AgentAttach::Reopen
            }
        }
        _ => AgentAttach::Use,
    }
}

/// The refusal when an agent can't run in the user's open transaction.
pub(crate) fn agent_refused_text(name: &str) -> String {
    format!(
        "{name} can't run here yet: this terminal's connection doesn't carry {name}'s access, and a transaction is open on it. Commit or roll back, then {name} runs with its own access."
    )
}

/// The terminal's memory of its agent.
#[derive(Debug, Clone, Default)]
pub(crate) struct AgentMemory {
    /// The agent connected now, or the one that last was.
    pub last: Option<LastAgent>,
    /// Whether that agent holds the connection, so Release shows (14i; the
    /// shell clears it after the grace or with the preference off).
    pub holds: bool,
    pub rolled_back: Option<RolledBack>,
}

impl AgentMemory {
    /// An agent took this terminal: remember it, keeping a session token
    /// already known for the same agent.
    pub fn connected(&mut self, name: &str) {
        // Its registered name comes again with the live session's identity
        // (`named`): a new session of the same program may be another agent,
        // and a stale name would say the wrong one.
        let session = self.last.take().filter(|l| l.name == name).and_then(|l| l.session);
        self.last = Some(LastAgent { name: name.to_string(), session, display: None });
        self.holds = true;
    }

    /// The agent's registered name, once known (register, resume, rename):
    /// kept with the remembered agent of that program.
    pub fn named(&mut self, program: &str, display: Option<&str>) {
        if let Some(l) = self.last.as_mut().filter(|l| l.name == program)
            && let Some(d) = display.filter(|d| !d.is_empty())
        {
            l.display = Some(d.to_string());
        }
    }

    /// Given back on reopen (or a session token filled in by 14j).
    pub fn remember(&mut self, agent: Option<LastAgent>) {
        self.holds = agent.is_some();
        self.last = agent;
    }

    /// Forgets the agent. Whether there was one to forget.
    pub fn release(&mut self) -> bool {
        self.holds = false;
        self.last.take().is_some()
    }

    pub fn note_rolled_back(&mut self, after: Option<u64>, when: RolledBackWhen, writes: usize) {
        self.rolled_back = Some(RolledBack { after, when, writes, rows: 0, at: None, text: rolled_back_text(when, writes) });
    }

    /// Rolled back without the user while open (never `User`). `unknown`:
    /// no write was counted, and whether it held one isn't known.
    #[allow(clippy::too_many_arguments)]
    pub fn note_auto_rolled_back(&mut self, after: Option<u64>, cause: jnana_db::RollbackCause, writes: usize, rows: u64, limit: Option<std::time::Duration>, at: &str, cut: &str, unknown: bool) {
        let mut text = auto_rolled_back_text(cause, writes, rows, limit, at, cut);
        if unknown {
            text.push_str(" · whether it held changes isn’t known");
        }
        self.rolled_back = Some(RolledBack { after, when: RolledBackWhen::Automatically(cause), writes, rows, at: Some(at.to_string()), text });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claude(session: Option<&str>) -> LastAgent {
        LastAgent { name: "Claude Code".into(), session: session.map(str::to_string), display: None }
    }

    /// Run 6: a resumed or restored agent keeps its registered name; the
    /// program's shows only before it registers.
    #[test]
    fn the_remembered_agent_keeps_its_registered_name() {
        let mut m = AgentMemory::default();
        m.connected("Claude Code");
        assert_eq!(m.last.as_ref().map(LastAgent::shown_name), Some("Claude Code"), "before register");
        m.named("Claude Code", Some("Qa21Bot"));
        assert_eq!(m.last.as_ref().map(LastAgent::shown_name), Some("Qa21Bot"));
        m.named("Cursor", Some("OtherBot"));
        assert_eq!(m.last.as_ref().map(LastAgent::shown_name), Some("Qa21Bot"), "another program's name isn't taken");
        // Saved and restored with the tab; older files without it load.
        let saved = serde_json::to_string(m.last.as_ref().unwrap()).unwrap();
        let back: LastAgent = serde_json::from_str(&saved).unwrap();
        assert_eq!(back.shown_name(), "Qa21Bot");
        let old: LastAgent = serde_json::from_str(r#"{"name":"Claude Code","session":"as_1"}"#).unwrap();
        assert_eq!((old.display.as_deref(), old.shown_name()), (None, "Claude Code"));
        let strip = strip_copy(back.shown_name(), false);
        assert_eq!(strip.lead, "Qa21Bot · not connected. ");
        // A session connecting takes its name from its own identity again
        // (a new session of the program may be another agent).
        m.connected("Claude Code");
        assert_eq!(m.last.as_ref().map(LastAgent::shown_name), Some("Claude Code"));
        m.named("Claude Code", Some("Qa21Bot"));
        assert_eq!(m.last.as_ref().map(LastAgent::shown_name), Some("Qa21Bot"), "resumed: named again");
    }

    #[test]
    fn a_terminal_no_agent_used_has_no_last_agent() {
        let m = AgentMemory::default();
        assert_eq!(m.last, None);
        assert!(!m.holds);
    }

    #[test]
    fn a_terminal_an_agent_works_in_remembers_it() {
        let mut m = AgentMemory::default();
        m.connected("Claude Code");
        assert_eq!(m.last, Some(claude(None)));
        assert!(m.holds, "Release shows while it holds the connection");
    }

    #[test]
    fn the_same_agent_coming_back_keeps_its_session_token() {
        let mut m = AgentMemory::default();
        m.remember(Some(claude(Some("as_7f3k"))));
        m.connected("Claude Code");
        assert_eq!(m.last, Some(claude(Some("as_7f3k"))));
        m.connected("Cursor");
        assert_eq!(m.last, Some(LastAgent { name: "Cursor".into(), session: None, display: None }), "another agent's token is not kept");
    }

    #[test]
    fn set_last_agent_then_release_forgets_it() {
        let mut m = AgentMemory::default();
        m.remember(Some(claude(Some("as_7f3k"))));
        assert_eq!(m.last, Some(claude(Some("as_7f3k"))));
        assert!(m.holds);
        assert!(m.release(), "there was an agent to release: the tab emits AgentReleased");
        assert_eq!(m.last, None);
        assert!(!m.holds);
        assert!(!m.release(), "nothing left to release: no second event");
    }

    #[test]
    fn last_agent_round_trips_through_the_saved_session() {
        let a = claude(Some("as_7f3k"));
        let json = serde_json::to_string(&a).unwrap();
        assert_eq!(serde_json::from_str::<LastAgent>(&json).unwrap(), a);
    }

    #[test]
    fn rolled_back_copy() {
        assert_eq!(rolled_back_text(RolledBackWhen::ConnectionClosed, 0), "Rolled back when the connection closed");
        assert_eq!(rolled_back_text(RolledBackWhen::JnanaQuit, 0), "Rolled back when Jnana quit");
        assert_eq!(rolled_back_text(RolledBackWhen::ConnectionClosed, 1), "Rolled back when the connection closed (1 write)");
        assert_eq!(rolled_back_text(RolledBackWhen::JnanaQuit, 2), "Rolled back when Jnana quit (2 writes)");
        use jnana_db::RollbackCause as C;
        let five = Some(std::time::Duration::from_secs(300));
        assert_eq!(auto_rolled_back_text(C::Timeout, 1, 1, five, "15:58", ""), "Rolled back automatically · left open 5 minutes · 1 row change undone · 15:58");
        assert_eq!(auto_rolled_back_text(C::SessionLost, 2, 7, None, "15:58", "The connection dropped"), "The connection dropped; the server undoes the transaction · 7 row changes undone · 15:58");
        assert_eq!(auto_rolled_back_text(C::Server, 1, 0, None, "09:01", ""), "Rolled back automatically · the server rolled it back · 1 write undone · 09:01");
        assert_eq!(auto_rolled_back_text(C::Failed, 0, 0, None, "09:01", ""), "Rolled back automatically · a statement in it failed · 09:01");
        assert_eq!(auto_rolled_back_text(C::Timeout, 1, 1, Some(std::time::Duration::from_secs(90)), "1:00", ""), "Rolled back automatically · left open 90 seconds · 1 row change undone · 1:00");
        let mut m = AgentMemory::default();
        m.note_rolled_back(Some(4), RolledBackWhen::JnanaQuit, 2);
        assert_eq!(
            m.rolled_back,
            Some(RolledBack { after: Some(4), when: RolledBackWhen::JnanaQuit, writes: 2, rows: 0, at: None, text: "Rolled back when Jnana quit (2 writes)".into() })
        );
    }

    fn agent(read_only: bool) -> jnana_db::AgentSession {
        jnana_db::AgentSession { name: "Claude Code".into(), read_only, ask_writes: false }
    }

    #[test]
    fn a_read_only_agent_never_runs_in_a_session_opened_without_its_access() {
        let ro = agent(true);
        // Resumed into a terminal the user had already opened (14j).
        assert_eq!(agent_attach(None, Some(&ro), true, false), AgentAttach::Reopen, "reopened read-only before it runs: a write is refused");
        assert_eq!(agent_attach(None, Some(&ro), true, true), AgentAttach::Refuse, "the user's open transaction is not rolled back for it");
        assert_eq!(agent_attach(None, Some(&ro), false, true), AgentAttach::Use, "the user's own runs keep the session");
        // A session opened for the same agent with read-write access is not enough.
        assert_eq!(agent_attach(Some(&agent(false)), Some(&ro), true, false), AgentAttach::Reopen);
        // Opened for it: its runs are read-only there already.
        assert_eq!(agent_attach(Some(&ro), Some(&ro), true, true), AgentAttach::Use);
        // Another agent's session doesn't carry this one's access.
        let other = jnana_db::AgentSession { name: "Cursor".into(), ..ro.clone() };
        assert_eq!(agent_attach(Some(&other), Some(&ro), true, false), AgentAttach::Reopen);
        // No agent (released): the user's terminal.
        assert_eq!(agent_attach(Some(&ro), None, false, false), AgentAttach::Use);
        assert!(agent_refused_text("Claude Code").starts_with("Claude Code can't run here yet"));
    }

    #[test]
    fn strip_copy_follows_the_canvas() {
        let on = strip_copy("Claude Code", true);
        assert_eq!(on.lead, "Claude Code is working in this tab. ");
        assert_eq!(on.rest, "Watch it here, and type at your prompt too.");
        assert!(!on.gone);
        let off = strip_copy("Claude Code", false);
        assert_eq!(off.lead, "Claude Code · not connected. ");
        assert_eq!(off.rest, "Its blocks stay here. Use this terminal as usual; Claude Code takes it back if it returns.");
        assert!(off.gone);
        let stopped = strip_stopped_copy("Qa32Bot", "Hang");
        assert_eq!(format!("{}{}", stopped.lead, stopped.rest), "Qa32Bot · its open was stopped. You pressed Esc before Hang connected; Try again opens it.");
        assert!(stopped.gone, "muted, as not connected");
    }
}
