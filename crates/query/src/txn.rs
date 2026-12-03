//! Production commits: on a connection that confirms commits (Production,
//! always), a run that writes leaves its transaction open, and nothing is
//! committed until the user chooses Commit. Boards ProdConfirm,
//! ProdConfirmFile and ProdDDL (phase 2 canvas) and TxGuard (phase 3).
//!
//! - [`Transactions`] keeps each connection's pending commit (the statements
//!   and rows waiting, the tab that ran them, the auto-rollback deadline),
//!   commits or rolls it back, and rolls it back by itself when the
//!   deadline passes. The connection tab's Uncommitted pill, the strip
//!   under the output bar and the gutter's pending marks all read it.
//! - [`implicit_commit`] names DDL that MySQL and Oracle commit at once, so
//!   the tab asks before running it ([`confirm_implicit_commit`]).
//! - [`guard`] asks before a tab or connection closes, or the session is
//!   replaced, while a transaction is open (Cancel has the default focus).
//!
//! The database side (opening the transaction around a write, `commit`,
//! `rollback`) belongs to `jnana-db`; this module reads the session's
//! transaction state after each run and never retries anything.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, WindowExt as _, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, Entity, EntityId, EventEmitter, FocusHandle, Global, InteractiveElement as _,
    ParentElement as _, StatefulInteractiveElement as _,
    SharedString, Styled as _, Task, Window, div, rems,
};
use jnana_connections::Connections;
use jnana_db::{ConnectionProfile, Engine};
use uuid::Uuid;

/// Whether runs on `profile` wait for Commit: Production always does, and
/// any connection with "Confirm commits" on.
pub fn confirms_commits(profile: &ConnectionProfile) -> bool {
    profile.confirms_commits()
}

/// How long a pending commit on `profile` waits before it rolls back by
/// itself (5 minutes unless the connection says otherwise).
/// `None`: auto-rollback is off for this connection.
pub fn auto_rollback(profile: &ConnectionProfile) -> Option<Duration> {
    profile.auto_rollback
}

/// "nfs-prod (Production)", or just the name when it has no marked role.
pub fn connection_label(profile: &ConnectionProfile) -> String {
    match profile.environment.filter(|e| e.is_marked()) {
        Some(env) => format!("{} ({})", profile.display_name(), env.label()),
        None => profile.display_name(),
    }
}

/// The writes of one transaction, waiting for Commit or Roll back.
#[derive(Clone, Debug, PartialEq)]
pub struct PendingCommit {
    /// Statements that changed rows, in run order.
    statements: usize,
    /// Rows they changed, together.
    rows: u64,
    /// The verb of the only statement ("UPDATE"); `None` for several.
    verb: Option<String>,
    /// The query tab that ran them, and the file statements (0-based) its
    /// gutter marks as pending.
    tab: Option<EntityId>,
    marks: Vec<usize>,
    /// When it rolls back by itself; `None` with auto-rollback off.
    deadline: Option<Instant>,
}

impl PendingCommit {
    pub fn statements(&self) -> usize {
        self.statements
    }

    pub fn rows(&self) -> u64 {
        self.rows
    }

    /// The query tab whose run opened the transaction.
    pub fn tab(&self) -> Option<EntityId> {
        self.tab
    }

    /// The statements (0-based, in the tab's file) waiting for Commit.
    pub fn marks(&self) -> &[usize] {
        &self.marks
    }

    /// How long until it rolls back by itself.
    pub fn remaining(&self, now: Instant) -> Option<Duration> {
        self.deadline.map(|d| d.saturating_duration_since(now))
    }

    /// The strip's sentence after "Not committed yet.":
    /// "UPDATE changed 42 rows in nfs-prod (Production)." or
    /// "2 statements changed 57 rows in nfs-prod (Production)."
    pub fn summary(&self, connection: &str) -> String {
        let rows = jnana_db::fmt::count(self.rows);
        let rows = format!("{rows} row{}", if self.rows == 1 { "" } else { "s" });
        match (&self.verb, self.statements) {
            (Some(verb), 1) => format!("{verb} changed {rows} in {connection}."),
            (_, n) => format!("{n} statement{} changed {rows} in {connection}.", if n == 1 { "" } else { "s" }),
        }
    }
}

/// What one finished run wrote, for [`Transactions::record`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RunWrites {
    /// Each write: its SQL and the rows it changed.
    pub writes: Vec<(String, u64)>,
    /// The file statements (0-based) of those writes, for the gutter.
    pub marks: Vec<usize>,
    pub tab: Option<EntityId>,
    /// How long the pending commit may wait (see [`auto_rollback`]).
    pub auto_rollback: Option<Duration>,
}

/// "4:32".
pub fn countdown(d: Duration) -> String {
    let secs = d.as_secs();
    format!("{}:{:02}", secs / 60, secs % 60)
}

/// "Rolls back in 4:32 if left open".
pub fn countdown_label(d: Duration) -> String {
    format!("Rolls back in {} if left open", countdown(d))
}

/// What happened to a pending commit.
#[derive(Clone, Debug, PartialEq)]
pub enum TxEvent {
    /// A pending commit began or grew, or its clock ticked.
    Changed(Uuid),
    Committed(Uuid),
    /// Rolled back: by the user, or (`auto`) when its time ran out.
    RolledBack { connection: Uuid, auto: bool },
    /// Commit or rollback failed: the server's message.
    Failed { connection: Uuid, message: String },
}

/// Every connection's pending commit. One entity, stored as a global.
pub struct Transactions {
    pending: HashMap<Uuid, PendingCommit>,
    /// Ticks the countdown once a second while anything is pending.
    ticker: Option<Task<()>>,
    /// Commits and rollbacks in flight.
    busy: HashMap<Uuid, Task<()>>,
}

impl EventEmitter<TxEvent> for Transactions {}

struct GlobalTransactions(Entity<Transactions>);
impl Global for GlobalTransactions {}

pub fn init(cx: &mut App) {
    if cx.has_global::<GlobalTransactions>() {
        return;
    }
    let entity = cx.new(|_| Transactions { pending: HashMap::new(), ticker: None, busy: HashMap::new() });
    cx.set_global(GlobalTransactions(entity));
}

impl Transactions {
    pub fn global(cx: &App) -> Entity<Transactions> {
        cx.global::<GlobalTransactions>().0.clone()
    }

    /// The global, when [`init`] ran.
    pub fn try_global(cx: &App) -> Option<Entity<Transactions>> {
        cx.try_global::<GlobalTransactions>().map(|g| g.0.clone())
    }

    /// The global, installing it first when needed (tabs made in tests).
    pub fn ensure(cx: &mut App) -> Entity<Transactions> {
        init(cx);
        Self::global(cx)
    }

    pub fn pending(&self, connection: Uuid) -> Option<&PendingCommit> {
        self.pending.get(&connection)
    }

    /// Whether a commit or rollback of `connection` is in flight.
    pub fn is_busy(&self, connection: Uuid) -> bool {
        self.busy.contains_key(&connection)
    }

    /// Adds a run's writes to `connection`'s pending commit, starting one
    /// (and its auto-rollback clock) when there is none.
    pub fn record(&mut self, connection: Uuid, run: RunWrites, now: Instant, cx: &mut Context<Self>) {
        if run.writes.is_empty() {
            return;
        }
        let verb = |sql: &str| jnana_db::sql::leading_keywords(sql, 1).into_iter().next();
        let entry = self.pending.entry(connection).or_insert_with(|| PendingCommit {
            statements: 0,
            rows: 0,
            verb: None,
            tab: run.tab,
            marks: Vec::new(),
            deadline: run.auto_rollback.map(|d| now + d),
        });
        for (sql, rows) in &run.writes {
            entry.verb = if entry.statements == 0 { verb(sql) } else { None };
            entry.statements += 1;
            entry.rows += rows;
        }
        if entry.tab == run.tab || entry.tab.is_none() {
            entry.tab = run.tab;
            for mark in &run.marks {
                if !entry.marks.contains(mark) {
                    entry.marks.push(*mark);
                }
            }
        }
        self.ensure_ticker(cx);
        cx.emit(TxEvent::Changed(connection));
        cx.notify();
    }

    /// Forgets `connection`'s pending commit without touching the server:
    /// the session that held it is gone (closed or replaced).
    pub fn forget(&mut self, connection: Uuid, cx: &mut Context<Self>) {
        if self.pending.remove(&connection).is_some() {
            cx.emit(TxEvent::Changed(connection));
            cx.notify();
        }
    }

    pub fn commit(&mut self, connection: Uuid, cx: &mut Context<Self>) {
        self.finish(connection, true, false, cx);
    }

    pub fn rollback(&mut self, connection: Uuid, cx: &mut Context<Self>) {
        self.finish(connection, false, false, cx);
    }

    /// Commits or rolls back on the server, then clears the pending commit.
    fn finish(&mut self, connection: Uuid, commit: bool, auto: bool, cx: &mut Context<Self>) {
        if self.busy.contains_key(&connection) {
            return;
        }
        let Some(conn) = Connections::global(cx).read(cx).connection(connection) else {
            // The session is gone, and its transaction with it: nothing was
            // committed, whichever was asked.
            if self.pending.remove(&connection).is_some() {
                cx.emit(if commit {
                    TxEvent::Failed {
                        connection,
                        message: "The session was closed, so nothing was committed.".into(),
                    }
                } else {
                    TxEvent::RolledBack { connection, auto }
                });
                cx.emit(TxEvent::Changed(connection));
                cx.notify();
            }
            return;
        };
        // TODO(1.3): commit / roll back the `txn_id` on screen. This shim
        // ends whatever transaction the session has open, and never sends the
        // automatic rollback itself (the session does: one sender).
        let work = jnana_ui::on_tokio(cx, async move {
            match conn.snapshot().txn.map(|t| t.id) {
                Some(_) if auto => Ok(()),
                Some(txn) if commit => conn.commit(txn).await,
                Some(txn) => conn.rollback(txn).await,
                None => Ok(()),
            }
        });
        let task = cx.spawn(async move |this, cx| {
            let result = work.await;
            _ = this.update(cx, |this, cx| {
                this.busy.remove(&connection);
                match result {
                    Ok(()) => {
                        this.pending.remove(&connection);
                        cx.emit(if commit {
                            TxEvent::Committed(connection)
                        } else {
                            TxEvent::RolledBack { connection, auto }
                        });
                    }
                    Err(e) => cx.emit(TxEvent::Failed { connection, message: format!("{e:#}") }),
                }
                Connections::global(cx).update(cx, |c, cx| c.notify_activity(cx));
                cx.notify();
            });
        });
        self.busy.insert(connection, task);
        cx.notify();
    }

    /// Ticks once a second while a commit is pending: the countdown moves,
    /// and a commit whose time ran out rolls back.
    fn ensure_ticker(&mut self, cx: &mut Context<Self>) {
        if self.ticker.is_some() {
            return;
        }
        self.ticker = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let go_on = this.update(cx, |this, cx| this.tick(Instant::now(), cx));
                if !matches!(go_on, Ok(true)) {
                    break;
                }
            }
        }));
    }

    /// The session rolled the transaction back by itself (its auto-rollback,
    /// or the server): the pending commit is gone.
    pub fn rolled_back_by_server(&mut self, connection: Uuid, cx: &mut Context<Self>) {
        if self.pending.remove(&connection).is_some() {
            cx.emit(TxEvent::RolledBack { connection, auto: true });
            cx.emit(TxEvent::Changed(connection));
            cx.notify();
        }
    }

    /// One tick at `now`; returns whether anything is still pending.
    pub fn tick(&mut self, now: Instant, cx: &mut Context<Self>) -> bool {
        // The session keeps the real clock (activity restarts it) and rolls
        // back by itself: follow it, and notice when it did.
        let ids: Vec<Uuid> = self.pending.keys().copied().collect();
        for id in ids {
            let Some(conn) = Connections::global(cx).read(cx).connection(id) else { continue };
            if self.busy.contains_key(&id) {
                continue;
            }
            if !conn.in_transaction() {
                self.rolled_back_by_server(id, cx);
            } else if let (Some(left), Some(p)) = (conn.auto_rollback_in(), self.pending.get_mut(&id)) {
                p.deadline = Some(now + left);
            }
        }
        let expired: Vec<Uuid> =
            self.pending.iter().filter(|(_, p)| p.remaining(now).is_some_and(|d| d.is_zero())).map(|(id, _)| *id).collect();
        for id in expired {
            self.finish(id, false, true, cx);
        }
        let ids: Vec<Uuid> = self.pending.keys().copied().collect();
        for id in ids {
            cx.emit(TxEvent::Changed(id));
        }
        cx.notify();
        if self.pending.is_empty() {
            self.ticker = None;
            false
        } else {
            true
        }
    }

    /// Moves `connection`'s deadline to `at` (tests).
    #[cfg(any(test, feature = "test-support"))]
    pub fn set_deadline(&mut self, connection: Uuid, at: Instant) {
        if let Some(p) = self.pending.get_mut(&connection) {
            p.deadline = Some(at);
        }
    }
}

/// The DDL in `sql` that `engine` commits at once (MySQL and Oracle):
/// "ALTER TABLE", "DROP INDEX", … `None` on PostgreSQL, whose DDL is
/// transactional, and for any other statement.
pub fn implicit_commit(engine: Engine, sql: &str) -> Option<String> {
    if engine == Engine::Postgres {
        return None;
    }
    let words = jnana_db::sql::leading_keywords(sql, 3);
    let first = words.first()?.as_str();
    if !matches!(first, "CREATE" | "ALTER" | "DROP" | "TRUNCATE" | "RENAME") {
        return None;
    }
    // "CREATE OR REPLACE VIEW" reads as "CREATE VIEW"; "TRUNCATE t" as TRUNCATE TABLE.
    let object = match words.get(1).map(String::as_str) {
        Some("OR") => words.get(2).filter(|w| *w == "REPLACE").and(sql_object_after_replace(sql)),
        Some(w) if is_object_word(w) => Some(w.to_string()),
        _ if first == "TRUNCATE" => Some("TABLE".into()),
        _ => None,
    };
    Some(match object {
        Some(object) => format!("{first} {object}"),
        None => first.to_string(),
    })
}

fn sql_object_after_replace(sql: &str) -> Option<String> {
    jnana_db::sql::leading_keywords(sql, 4).get(3).filter(|w| is_object_word(w)).cloned()
}

fn is_object_word(w: &str) -> bool {
    matches!(
        w,
        "TABLE" | "VIEW" | "INDEX" | "SEQUENCE" | "PROCEDURE" | "FUNCTION" | "PACKAGE" | "TRIGGER" | "SYNONYM" | "USER"
            | "SCHEMA" | "DATABASE" | "TYPE" | "MATERIALIZED" | "EVENT" | "ROLE" | "TABLESPACE"
    )
}

/// The pre-run question's title: "ALTER TABLE commits immediately on Oracle
/// and can’t be rolled back."
pub fn implicit_commit_title(verb: &str, engine: Engine) -> String {
    format!("{verb} commits immediately on {} and can’t be rolled back.", engine.label())
}

/// What the guard is protecting against.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuardReason {
    CloseTab,
    CloseConnection,
    Reconnect,
}

/// The guard's body: "Commit or roll back before closing this tab. Cancel
/// keeps it open. Otherwise it rolls back by itself in 4:32."
pub fn guard_body(reason: GuardReason, remaining: Option<Duration>) -> String {
    let (before, keeps) = match reason {
        GuardReason::CloseTab => ("closing this tab", "Cancel keeps it open."),
        GuardReason::CloseConnection => ("closing this connection", "Cancel keeps it open."),
        GuardReason::Reconnect => ("reconnecting", "Cancel keeps this session."),
    };
    let mut body = format!("Commit or roll back before {before}. {keeps}");
    if let Some(left) = remaining {
        body.push_str(&format!(" Otherwise it rolls back by itself in {}.", countdown(left)));
    }
    body
}

/// Asks before closing or reconnecting while `connection` has a transaction
/// open: "Transaction open on nfs-prod" with Cancel (the default focus),
/// Roll back and Commit. `then` runs after Roll back or Commit finished
/// (with `true`), never after Cancel.
pub fn guard(
    connection: Uuid,
    reason: GuardReason,
    window: &mut Window,
    cx: &mut App,
    then: impl FnOnce(&mut Window, &mut App) + 'static,
) {
    let name = Connections::global(cx).read(cx).profile(connection).map(|p| p.display_name()).unwrap_or_default();
    let title: SharedString = format!("Transaction open on {name}").into();
    let transactions = Transactions::ensure(cx);
    let then: Rc<RefCell<Option<Box<dyn FnOnce(&mut Window, &mut App)>>>> = Rc::new(RefCell::new(Some(Box::new(then))));
    let cancel_focus: FocusHandle = cx.focus_handle();
    let first = Cell::new(true);
    // 440px as drawn (at Jnana's 15px rem).
    let width = rems(29.3333).to_pixels(window.rem_size());
    window.open_dialog(cx, move |dialog, window, cx| {
        if first.replace(false) {
            cancel_focus.focus(window, cx);
        }
        let remaining = transactions.read(cx).pending(connection).and_then(|p| p.remaining(Instant::now()));
        let answer = |commit: bool| {
            let then = then.clone();
            let transactions = transactions.clone();
            move |_: &gpui_kit::ClickEvent, window: &mut Window, cx: &mut App| {
                window.close_dialog(cx);
                let then = then.borrow_mut().take();
                finish_then(&transactions, connection, commit, then, window, cx);
            }
        };
        dialog
            .w(width)
            .centered()
            .close_button(false)
            .title(title.clone())
            .child(
                v_flex().child({
                    let body: SharedString = guard_body(reason, remaining).into();
                    div()
                        .id("tx-guard-body")
                        .test_support()
                        .aria_label(SharedString::from(format!("{title}. {body}")))
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(body)
                }),
            )
            .footer(
                DialogFooter::new()
                    .w_full()
                    .child(
                        Button::new("tx-guard-cancel")
                            .outline()
                            .label("Cancel")
                            .track_focus(&cancel_focus)
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(div().flex_1())
                    .child(Button::new("tx-guard-rollback").outline().label("Roll back").on_click(answer(false)))
                    .child(Button::new("tx-guard-commit").warning().label("Commit").on_click(answer(true))),
            )
    });
}

/// Commits or rolls back `connection` (also a transaction Jnana did not
/// record, such as one the user's own BEGIN opened), then runs `then` once
/// the server answered without error.
fn finish_then(
    transactions: &Entity<Transactions>,
    connection: Uuid,
    commit: bool,
    then: Option<Box<dyn FnOnce(&mut Window, &mut App)>>,
    window: &mut Window,
    cx: &mut App,
) {
    let recorded = transactions.read(cx).pending(connection).is_some();
    if recorded {
        let handle = window.window_handle();
        let then = RefCell::new(then);
        // Waits for this connection's answer once; later events find `then` taken.
        cx.subscribe(transactions, move |_, event: &TxEvent, cx| {
            let done = match event {
                TxEvent::Committed(id) | TxEvent::RolledBack { connection: id, .. } => *id == connection,
                TxEvent::Failed { connection: id, .. } => {
                    if *id == connection {
                        then.borrow_mut().take();
                    }
                    false
                }
                TxEvent::Changed(_) => false,
            };
            if done && let Some(then) = then.borrow_mut().take() {
                _ = handle.update(cx, |_, window, cx| then(window, cx));
            }
        })
        .detach();
        transactions.update(cx, |t, cx| if commit { t.commit(connection, cx) } else { t.rollback(connection, cx) });
        return;
    }
    let Some(conn) = Connections::global(cx).read(cx).connection(connection) else {
        if let Some(then) = then {
            then(window, cx);
        }
        return;
    };
    // TODO(1.3): send the `txn_id` on screen; this shim ends whatever is open.
    let work = jnana_ui::on_tokio(cx, async move {
        match conn.snapshot().txn.map(|t| t.id) {
            Some(txn) if commit => conn.commit(txn).await,
            Some(txn) => conn.rollback(txn).await,
            None => Ok(()),
        }
    });
    window
        .spawn(cx, async move |cx| {
            let ok = work.await.is_ok();
            _ = cx.update(|window, cx| {
                Connections::global(cx).update(cx, |c, cx| c.notify_activity(cx));
                if ok && let Some(then) = then {
                    then(window, cx);
                }
            });
        })
        .detach();
}

/// Asks before running DDL that commits at once on a connection that
/// confirms commits: "ALTER TABLE commits immediately on Oracle and can’t
/// be rolled back." / "Run it on nfs-ora (Production)?", Cancel and Run.
pub fn confirm_implicit_commit(
    verb: &str,
    engine: Engine,
    connection: &str,
    window: &mut Window,
    cx: &mut App,
    run: impl Fn(&mut Window, &mut App) + 'static,
) {
    let title: SharedString = implicit_commit_title(verb, engine).into();
    let body: SharedString = format!("Run it on {connection}?").into();
    let run = Rc::new(run);
    let cancel_focus: FocusHandle = cx.focus_handle();
    let first = Cell::new(true);
    let width = rems(29.3333).to_pixels(window.rem_size());
    window.open_dialog(cx, move |dialog, window, cx| {
        if first.replace(false) {
            cancel_focus.focus(window, cx);
        }
        let run = run.clone();
        dialog
            .w(width)
            .centered()
            .close_button(false)
            .title(title.clone())
            .child(
                v_flex().child(
                    div()
                        .id("implicit-commit-body")
                        .test_support()
                        .aria_label(SharedString::from(format!("{title} {body}")))
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(body.clone()),
                ),
            )
            .footer(
                DialogFooter::new()
                    .child(
                        Button::new("implicit-commit-cancel")
                            .outline()
                            .label("Cancel")
                            .track_focus(&cancel_focus)
                            .on_click(|_, window, cx| window.close_dialog(cx)),
                    )
                    .child(Button::new("implicit-commit-run").warning().label("Run").on_click(move |_, window, cx| {
                        window.close_dialog(cx);
                        run(window, cx);
                    })),
            )
    });
}

/// The strip's Commit button and the guard's: warning filled, small.
pub(crate) fn commit_button(id: &'static str) -> Button {
    Button::new(id).warning().small().label("Commit")
}

#[cfg(test)]
mod tests {
    use super::*;
    use jnana_db::Environment;

    fn pending(writes: &[(&str, u64)]) -> PendingCommit {
        let mut p = PendingCommit {
            statements: 0,
            rows: 0,
            verb: None,
            tab: None,
            marks: vec![],
            deadline: Some(Instant::now() + jnana_db::DEFAULT_AUTO_ROLLBACK),
        };
        for (sql, rows) in writes {
            p.verb = if p.statements == 0 { jnana_db::sql::leading_keywords(sql, 1).into_iter().next() } else { None };
            p.statements += 1;
            p.rows += rows;
        }
        p
    }

    #[test]
    fn the_strip_names_what_waits() {
        let one = pending(&[("UPDATE orders SET a = 1", 42)]);
        assert_eq!(one.summary("nfs-prod (Production)"), "UPDATE changed 42 rows in nfs-prod (Production).");
        let two = pending(&[("DELETE FROM a RETURNING *", 50), ("update b set c = 1", 7)]);
        assert_eq!(two.summary("nfs-prod (Production)"), "2 statements changed 57 rows in nfs-prod (Production).");
        let row = pending(&[("INSERT INTO t VALUES (1)", 1)]);
        assert_eq!(row.summary("x"), "INSERT changed 1 row in x.");
    }

    #[test]
    fn the_countdown_reads_minutes_and_seconds() {
        assert_eq!(countdown(Duration::from_secs(272)), "4:32");
        assert_eq!(countdown(Duration::from_secs(5)), "0:05");
        assert_eq!(countdown_label(Duration::from_secs(300)), "Rolls back in 5:00 if left open");
    }

    #[test]
    fn only_mysql_and_oracle_ddl_commits_implicitly() {
        assert_eq!(implicit_commit(Engine::Oracle, "ALTER TABLE t ADD reviewed_by varchar2(30)"), Some("ALTER TABLE".into()));
        assert_eq!(implicit_commit(Engine::MySql, "drop index i on t"), Some("DROP INDEX".into()));
        assert_eq!(implicit_commit(Engine::MySql, "TRUNCATE t"), Some("TRUNCATE TABLE".into()));
        assert_eq!(implicit_commit(Engine::Oracle, "CREATE OR REPLACE VIEW v AS SELECT 1 FROM dual"), Some("CREATE VIEW".into()));
        assert_eq!(implicit_commit(Engine::Postgres, "ALTER TABLE t ADD c int"), None);
        assert_eq!(implicit_commit(Engine::Oracle, "UPDATE t SET a = 1"), None);
        assert_eq!(implicit_commit(Engine::Oracle, "SELECT 1 FROM dual"), None);
        assert_eq!(
            implicit_commit_title("ALTER TABLE", Engine::Oracle),
            "ALTER TABLE commits immediately on Oracle and can’t be rolled back."
        );
    }

    #[test]
    fn the_guard_says_what_cancel_keeps() {
        assert_eq!(
            guard_body(GuardReason::CloseTab, Some(Duration::from_secs(272))),
            "Commit or roll back before closing this tab. Cancel keeps it open. Otherwise it rolls back by itself in 4:32."
        );
        assert_eq!(
            guard_body(GuardReason::Reconnect, None),
            "Commit or roll back before reconnecting. Cancel keeps this session."
        );
    }

    #[test]
    fn production_confirms_commits() {
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.name = "nfs-prod".into();
        assert!(!confirms_commits(&p));
        assert_eq!(connection_label(&p), "nfs-prod");
        assert_eq!(auto_rollback(&p), Some(Duration::from_secs(300)));
        p.confirm_commits = true;
        assert!(confirms_commits(&p));
        p.confirm_commits = false;
        p.environment = Some(Environment::Production);
        assert!(confirms_commits(&p));
        assert_eq!(connection_label(&p), "nfs-prod (Production)");
    }
}
