//! What the control lane sends Oracle to cancel a statement, and what it says
//! of the answer.
//!
//! Not here: the lane itself and when a cancel is possible (`crate::control`,
//! the parent's `cancel_precheck`); the TNS break (`crate::control`).

/// The query that finds the session again by its auditing id. A parallel
/// query's slaves share it.
pub(crate) fn session_lookup(audsid: u64) -> String {
    format!("SELECT sid || ',' || serial# FROM v$session WHERE audsid = {audsid} AND type = 'USER'")
}

/// The `sid,serial` to cancel, from the one `known` since connect and what
/// [`session_lookup`] answered: the row with the known sid, else the only row
/// there is, else the known one. Never one of several that are all strange.
pub(crate) fn session_now<'a>(known: &'a str, rows: &'a [Option<String>]) -> &'a str {
    let sid = |s: &'a str| s.split(',').next().unwrap_or_default();
    let mine = rows.iter().flatten().find(|row| sid(row) == sid(known));
    match (mine, rows) {
        (Some(row), _) | (None, [Some(row)]) => row,
        _ => known,
    }
}

/// Requires ALTER SYSTEM; Oracle 18c and later.
pub(crate) fn cancel_statement(sid_serial: &str) -> String {
    format!("ALTER SYSTEM CANCEL SQL '{sid_serial}'")
}

/// The server's refusal of the cancel, in words where it is one of those that
/// say the session isn't the one named.
pub(crate) fn cancel_refused(said: &str) -> String {
    if ["ORA-00029", "ORA-00030", "ORA-00026"].iter().any(|code| said.contains(code)) {
        format!("Oracle refused to cancel: it doesn’t take the session’s number as this session’s ({said})")
    } else {
        said.to_string()
    }
}
