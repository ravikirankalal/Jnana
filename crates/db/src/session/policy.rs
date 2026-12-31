//! The rules a session applies to transactions: the profile's timers
//! ([`TxnPolicy`]), what a statement does to the open transaction
//! ([`TxnStep`], [`TxnEnd`], [`Purpose`]) and what the server says about it
//! ([`ServerTxn`]).
//!
//! Not here: the state machine that applies them ([`super::SessionCore`]),
//! the dialect-specific step rules (`sql`), the statement classes (`safety.rs`).

use super::*;

/// The profile's timers and reconnect rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TxnPolicy {
    /// An open transaction rolls back after this long without a statement.
    pub auto_rollback: Option<Duration>,
    /// Ping an idle session this often.
    pub keep_alive: Option<Duration>,
    /// Whether a lost session reconnects by itself on its next use.
    pub reconnect: ReconnectMode,
}

impl TxnPolicy {
    pub fn of(profile: &ConnectionProfile) -> Self {
        Self { auto_rollback: profile.auto_rollback, keep_alive: profile.keep_alive, reconnect: profile.reconnect }
    }
}

/// What a successful statement does to the transaction, by the engine's rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TxnStep {
    None,
    /// BEGIN, START TRANSACTION; Oracle DML.
    Opens,
    /// COMMIT, END; DDL on MySQL and Oracle (implicit commit).
    Commits,
    /// ROLLBACK, ABORT (not ROLLBACK TO SAVEPOINT).
    RollsBack,
    /// Commits the open transaction, if any, and opens the next one:
    /// `COMMIT AND CHAIN`; MySQL's BEGIN / START TRANSACTION (an implicit
    /// commit of the open one).
    CommitsAndOpens,
    /// `ROLLBACK AND CHAIN`: rolls back and opens the next one.
    RollsBackAndOpens,
    /// A statement that commits by its words, where the server says the same
    /// transaction is still open (Oracle's private temporary tables): nothing
    /// is committed, and it is no write of the transaction.
    Kept,
}

impl TxnStep {
    /// The step by the engine's rules in autocommit mode (see
    /// [`TxnStep::with`]).
    pub fn of(stmt: &str, engine: Engine) -> Self {
        Self::with(stmt, engine, false)
    }

    /// The step of `stmt` on a session where `autocommit_off` (MySQL on a
    /// confirm-commits connection, decision D8). Beyond the engine's own
    /// rules ([`TxnStep::explicit`]):
    /// - on Oracle, any successful write opens a transaction (PL/SQL
    ///   blocks, `CALL`, unknown statements), since nothing autocommits;
    /// - on MySQL with autocommit off, a write, or a session statement that
    ///   reads tables (`SET @x = (SELECT f())`), opens one too.
    pub fn with(stmt: &str, engine: Engine, autocommit_off: bool) -> Self {
        engine.dialect().txn_step(stmt, autocommit_off)
    }

    /// The step by the statement's own words (the dialects' shared core).
    /// `begin_commits`: BEGIN / START TRANSACTION commits an open
    /// transaction first (MySQL); `chains`: `COMMIT AND CHAIN` and `ROLLBACK
    /// AND CHAIN` open the next one.
    pub(crate) fn explicit(stmt: &str, effect: crate::sql::TxnEffect, begin_commits: bool, chains: bool) -> Self {
        let chained = || {
            let w = crate::sql::leading_keywords(stmt, 8);
            w.windows(2).any(|p| p[0] == "AND" && p[1] == "CHAIN")
        };
        match effect {
            crate::sql::TxnEffect::Opens if begin_commits => TxnStep::CommitsAndOpens,
            crate::sql::TxnEffect::Opens => TxnStep::Opens,
            crate::sql::TxnEffect::None => TxnStep::None,
            crate::sql::TxnEffect::Closes => match crate::sql::first_keyword(stmt).as_str() {
                "ROLLBACK" | "ABORT" if chains && chained() => TxnStep::RollsBackAndOpens,
                "ROLLBACK" | "ABORT" => TxnStep::RollsBack,
                "COMMIT" | "END" if chains && chained() => TxnStep::CommitsAndOpens,
                _ => TxnStep::Commits,
            },
        }
    }
}

/// How a transaction is ended on purpose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TxnEnd {
    Commit,
    Rollback(RollbackCause),
}

/// Why a statement was sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    Statement,
    /// A statement of a [`crate::gate::Guard`] around a user statement
    /// (`BEGIN READ ONLY` … `ROLLBACK`): it moves nothing but the clock.
    Guard,
    /// The COMMIT / ROLLBACK that ends `txn` (after [`Input::Commit`],
    /// [`Input::Rollback`] or [`Action::Rollback`]).
    End { txn: TxnId, end: TxnEnd },
}

/// What the server said about the session's transaction right after a
/// statement (phase 14n), read with [`ServerTxn::query`] on the same
/// connection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerTxn {
    /// No transaction on the server: on PostgreSQL no transaction block
    /// (issue #111: not "no transaction id yet"); on MySQL no InnoDB
    /// transaction; on Oracle none that has written (Oracle has no BEGIN,
    /// and a write that changed nothing leaves nothing to commit).
    None,
    /// A transaction is open; `wrote` when it has changed rows.
    Open { wrote: bool },
    /// PostgreSQL: the transaction block is aborted (a statement failed in
    /// it; the protocol's status `E`): the check itself was refused with
    /// SQLSTATE 25P02. Only ROLLBACK works; COMMIT rolls back.
    Aborted,
}

impl ServerTxn {
    /// The statement that asks, per engine. One row, one column:
    /// - PostgreSQL: `wrote` when the transaction has an id
    ///   (`txid_current_if_assigned()`, 10+; still there in 13+, where
    ///   `pg_current_xact_id_if_assigned()` is its new name), else `open`
    ///   when a transaction block is open, else null. An id is assigned
    ///   only on the first change, so a block after BEGIN with only reads
    ///   or an UPDATE that matched nothing has none (issue #111). The block
    ///   test: this query is sent alone in the simple protocol, so outside
    ///   a block its own implicit transaction starts with it and `now()`
    ///   equals `statement_timestamp()` exactly; inside one `now()` is the
    ///   BEGIN's time, a round trip or more earlier. (sqlx keeps the
    ///   ReadyForQuery status private, so the protocol's own answer is out
    ///   of reach.)
    /// - MariaDB: `@@in_transaction` (1 while a transaction is open), which
    ///   any user may read and which touches no table, so the statement's
    ///   warnings stay. It says nothing about writes, so an open answer is
    ///   "open, not written" (as counted);
    /// - MySQL: not asked (`None`). Its only answers need privileges an
    ///   ordinary user lacks (`information_schema.innodb_trx` needs PROCESS),
    ///   and a probe must never need more than the user's own statement;
    /// - Oracle: the local transaction id, null when none is open.
    ///
    /// `server_version`: the server's version string (MariaDB says so).
    pub fn query(engine: Engine, server_version: &str) -> Option<&'static str> {
        match engine {
            Engine::Postgres => Some(
                "SELECT CASE WHEN txid_current_if_assigned() IS NOT NULL THEN 'wrote' \
                 WHEN now() <> statement_timestamp() THEN 'open' END",
            ),
            Engine::MySql if server_version.to_ascii_lowercase().contains("mariadb") => Some("SELECT @@in_transaction"),
            Engine::MySql => None,
            Engine::Oracle => Some("SELECT DBMS_TRANSACTION.LOCAL_TRANSACTION_ID FROM dual"),
        }
    }

    /// The answer to [`ServerTxn::query`]: `first` is the first row's first
    /// cell, `None` when there was no row or it was null.
    pub fn read(engine: Engine, first: Option<&str>) -> Self {
        match (engine, first.map(str::trim)) {
            (_, None) | (_, Some("")) => ServerTxn::None,
            // MariaDB's @@in_transaction.
            (Engine::MySql, Some("0")) => ServerTxn::None,
            (Engine::MySql, Some(_)) => ServerTxn::Open { wrote: false },
            (Engine::Postgres, Some("open")) => ServerTxn::Open { wrote: false },
            (Engine::Postgres | Engine::Oracle, Some(_)) => ServerTxn::Open { wrote: true },
        }
    }

    /// Whether to ask after a statement: not after a plain read that ran
    /// outside a transaction (so ordinary SELECTs pay nothing), and only for
    /// the user's statements ([`Purpose::Statement`]).
    pub fn worth_asking(class: StatementClass, step: TxnStep, purpose: Purpose, txn_open: bool) -> bool {
        purpose == Purpose::Statement && !(class == StatementClass::Read && step == TxnStep::None && !txn_open)
    }
}
