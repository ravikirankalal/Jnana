//! Which session a tab uses (step 5): the pure planning logic, unit-tested;
//! the methods that apply it sit on [`crate::Connections`].
//!
//! - A tab attaches lazily, when it first needs a session (its first run,
//!   or its table query). A tab that has not attached shows no tag.
//! - With a limit of 1 every tab uses S1 (connections that don't confirm
//!   commits keep one shared session).
//! - Otherwise a tab reuses an open session that has no tabs and no
//!   transaction, else opens one while under the limit. At the limit, a
//!   query or file tab the user created asks which session to join; table
//!   and restored tabs join one by themselves.
//! - Groups (several tabs on one session) are opt-in and not persisted.

use jnana_db::SessionId;

/// What kind of tab needs a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabRole {
    Query,
    File,
    Table,
    Restored,
}

/// Where a tab that needs a session goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plan {
    Use(SessionId),
    Open,
    /// At the limit: the user picks the session to join.
    Ask,
    AutoJoin(SessionId),
}

/// An open session, as the planner sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionSlot {
    pub id: SessionId,
    pub tabs: usize,
    pub txn_open: bool,
}

/// Pure: where a tab that needs a session goes (see the module docs).
pub fn plan_attach(open: &[SessionSlot], limit: u8, role: TabRole) -> Plan {
    if limit <= 1 {
        return Plan::Use(SessionId::FIRST);
    }
    let mut by_id: Vec<SessionSlot> = open.to_vec();
    by_id.sort_by_key(|s| s.id);
    if let Some(free) = by_id.iter().find(|s| s.tabs == 0 && !s.txn_open) {
        return Plan::Use(free.id);
    }
    if by_id.len() < limit as usize {
        return Plan::Open;
    }
    match role {
        TabRole::Query | TabRole::File => Plan::Ask,
        TabRole::Table | TabRole::Restored => auto_join(&by_id).map(Plan::AutoJoin).unwrap_or(Plan::Use(SessionId::FIRST)),
    }
}

/// The session a tab joins by itself: no open transaction and the fewest
/// tabs (lowest id on a tie); any session when all have a transaction.
pub fn auto_join(open: &[SessionSlot]) -> Option<SessionId> {
    let fewest = |slots: &mut dyn Iterator<Item = &SessionSlot>| slots.min_by_key(|s| (s.tabs, s.id)).map(|s| s.id);
    fewest(&mut open.iter().filter(|s| !s.txn_open)).or_else(|| fewest(&mut open.iter()))
}

/// Why a tab got no session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttachError {
    /// All sessions are in use: the user picks one to join (the picker),
    /// then [`crate::Connections::join`].
    Choose,
    /// The connection is not open.
    NotConnected,
    /// Opening a session failed; the server's message.
    Open(String),
}

/// Why a tab could not leave its group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LeaveError {
    /// All `limit` sessions are in use.
    AtLimit { limit: u8 },
    /// The tab is not in a group.
    NotGrouped,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot(id: u8, tabs: usize, txn_open: bool) -> SessionSlot {
        SessionSlot { id: SessionId::new(id), tabs, txn_open }
    }

    #[test]
    fn limit_one_is_always_s1() {
        assert_eq!(plan_attach(&[slot(1, 5, true)], 1, TabRole::Query), Plan::Use(SessionId::FIRST));
        assert_eq!(plan_attach(&[], 1, TabRole::Table), Plan::Use(SessionId::FIRST));
    }

    #[test]
    fn reuses_an_empty_session_without_a_transaction() {
        let open = [slot(1, 1, false), slot(3, 0, false), slot(2, 0, true)];
        assert_eq!(plan_attach(&open, 4, TabRole::Query), Plan::Use(SessionId::new(3)));
        // S1 at connect has no tabs yet: the first tab takes it.
        assert_eq!(plan_attach(&[slot(1, 0, false)], 4, TabRole::Query), Plan::Use(SessionId::FIRST));
    }

    #[test]
    fn opens_while_under_the_limit() {
        assert_eq!(plan_attach(&[slot(1, 1, false)], 4, TabRole::Query), Plan::Open);
        assert_eq!(plan_attach(&[slot(1, 1, false), slot(2, 1, true)], 3, TabRole::Table), Plan::Open);
    }

    #[test]
    fn at_the_limit_query_and_file_tabs_ask_tables_join() {
        let open = [slot(1, 2, false), slot(2, 1, true), slot(3, 1, false)];
        assert_eq!(plan_attach(&open, 3, TabRole::Query), Plan::Ask);
        assert_eq!(plan_attach(&open, 3, TabRole::File), Plan::Ask);
        // No transaction and the fewest tabs.
        assert_eq!(plan_attach(&open, 3, TabRole::Table), Plan::AutoJoin(SessionId::new(3)));
        assert_eq!(plan_attach(&open, 3, TabRole::Restored), Plan::AutoJoin(SessionId::new(3)));
    }

    #[test]
    fn prefers_no_transaction_then_any() {
        let open = [slot(1, 1, true), slot(2, 3, false)];
        assert_eq!(auto_join(&open), Some(SessionId::new(2)));
        let all_busy = [slot(1, 2, true), slot(2, 1, true)];
        assert_eq!(auto_join(&all_busy), Some(SessionId::new(2)));
        let tie = [slot(2, 1, false), slot(1, 1, false)];
        assert_eq!(auto_join(&tie), Some(SessionId::FIRST));
    }
}

/// A session's server id as the status bar and the session list show it:
/// "pid 48213", "thread 12", "SID 123,45" (the engine's noun, from its
/// capabilities).
pub fn session_id_label(engine: jnana_db::Engine, session_id: &str) -> gpui_kit::SharedString {
    format!("{} {session_id}", engine.capabilities().session_noun).into()
}
