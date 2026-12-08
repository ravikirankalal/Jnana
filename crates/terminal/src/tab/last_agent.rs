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
}

/// Why a terminal's open transaction ended while it was away.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RolledBackWhen {
    ConnectionClosed,
    JnanaQuit,
}

/// The faint line after the last block: "Rolled back when the connection
/// closed", with the writes it undid when there were any.
pub(crate) fn rolled_back_text(when: RolledBackWhen, writes: usize) -> String {
    let base = match when {
        RolledBackWhen::ConnectionClosed => "Rolled back when the connection closed",
        RolledBackWhen::JnanaQuit => "Rolled back when Jnana quit",
    };
    match writes {
        0 => base.to_string(),
        1 => format!("{base} (1 write)"),
        n => format!("{base} ({n} writes)"),
    }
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

/// Release's tooltip (canvas decision 4).
pub(crate) fn release_tooltip(connection: &str) -> String {
    format!("Frees {connection} for another agent")
}

/// A rolled-back note, drawn after block `after` (`None`: before the first).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RolledBack {
    pub after: Option<u64>,
    pub text: String,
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
        let session = self.last.take().filter(|l| l.name == name).and_then(|l| l.session);
        self.last = Some(LastAgent { name: name.to_string(), session });
        self.holds = true;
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
        self.rolled_back = Some(RolledBack { after, text: rolled_back_text(when, writes) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claude(session: Option<&str>) -> LastAgent {
        LastAgent { name: "Claude Code".into(), session: session.map(str::to_string) }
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
        assert_eq!(m.last, Some(LastAgent { name: "Cursor".into(), session: None }), "another agent's token is not kept");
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
        let mut m = AgentMemory::default();
        m.note_rolled_back(Some(4), RolledBackWhen::JnanaQuit, 2);
        assert_eq!(m.rolled_back, Some(RolledBack { after: Some(4), text: "Rolled back when Jnana quit (2 writes)".into() }));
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
        assert_eq!(release_tooltip("Local Postgres"), "Frees Local Postgres for another agent");
    }
}
