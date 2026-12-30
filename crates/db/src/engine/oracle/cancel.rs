//! What the control lane sends Oracle to cancel a statement, and what it says
//! of the answer.
//!
//! Not here: the lane itself and when a cancel is possible (`crate::control`,
//! the parent's `cancel_precheck`); the TNS break (`crate::control`).

use std::time::Duration;

/// What the lookup's row says where the control session can't see the
/// session's instance.
const ELSEWHERE: &str = "elsewhere";

/// The queries that find the session again by its auditing id, the first that
/// the user may run answering. `known` is `sid,serial,@instance`: `GV$SESSION`
/// sees every instance of a RAC, `V$SESSION` only the control session's own.
/// A parallel query's slaves share the auditing id.
pub(crate) fn session_lookups(known: &str, audsid: u64) -> Vec<String> {
    let own = format!("SELECT sid || ',' || serial# FROM v$session WHERE audsid = {audsid} AND type = 'USER'");
    let Some(instance) = known.split_once(",@").and_then(|(_, i)| i.parse::<u32>().ok()) else { return vec![own] };
    vec![
        format!("SELECT sid || ',' || serial# FROM gv$session WHERE inst_id = {instance} AND audsid = {audsid} AND type = 'USER'"),
        format!("{own}\nUNION ALL SELECT '{ELSEWHERE}' FROM dual WHERE SYS_CONTEXT('USERENV', 'INSTANCE') <> '{instance}'"),
    ]
}

/// What a [`session_lookups`] answer says of the session.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum SessionNow {
    /// Cancel this: `sid,serial`, with the instance as `known` has it.
    Is(String),
    /// The view was read and the session isn't in it: nothing runs.
    Gone,
    /// The answer doesn't tell: cancel what was read at connect.
    Unknown,
}

/// From the one `known` since connect and the rows: the row with the known
/// sid, else the only row there is. Never one of several that are all strange.
pub(crate) fn session_now(known: &str, rows: &[Option<String>]) -> SessionNow {
    let (id, instance) = match known.split_once(",@") {
        Some((id, instance)) => (id, format!(",@{instance}")),
        None => (known, String::new()),
    };
    if rows.is_empty() {
        return SessionNow::Gone;
    }
    if rows.iter().flatten().any(|row| row == ELSEWHERE) {
        return SessionNow::Unknown;
    }
    let sid = |s: &str| s.split(',').next().map(str::to_string);
    let mine = rows.iter().flatten().find(|row| sid(row) == sid(id));
    match (mine, rows) {
        (Some(row), _) | (None, [Some(row)]) => SessionNow::Is(format!("{row}{instance}")),
        _ => SessionNow::Unknown,
    }
}

/// Requires ALTER SYSTEM; Oracle 18c and later.
pub(crate) fn cancel_statement(sid_serial: &str) -> String {
    format!("ALTER SYSTEM CANCEL SQL '{sid_serial}'")
}

/// How long a cancel the server won't take yet is tried again, and how far
/// apart.
pub(crate) const CANCEL_AGAIN_FOR: Duration = Duration::from_secs(1);
pub(crate) const CANCEL_AGAIN_AFTER: Duration = Duration::from_millis(5);

/// ORA-00029, "session is not a user session": behind a dispatcher a session
/// is one only while a shared server works on it, so the same cancel is taken
/// a few tries later.
pub(crate) fn cancel_refused_for_now(said: &str) -> bool {
    said.contains("ORA-00029")
}

/// The server's refusal of the cancel, in words where it is one Jnana knows.
pub(crate) fn cancel_refused(said: &str) -> String {
    if cancel_refused_for_now(said) {
        format!("Oracle didn’t take the cancel, tried for a second ({said})")
    } else if ["ORA-00030", "ORA-00026"].iter().any(|code| said.contains(code)) {
        format!("Oracle refused to cancel: it doesn’t take the session’s number as this session’s ({said})")
    } else {
        said.to_string()
    }
}
