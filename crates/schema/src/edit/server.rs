//! What the Edit schema tab asks of the server ([`Server`]) and the live
//! answer: reads on the metadata session, and Apply on a query connection of
//! its own.
//!
//! Not here: when it asks (`read`, `checks`, `apply`), the SQL and how it
//! runs (`jnana_db::alter`).

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::{App, EntityId, SharedString};
use jnana_connections::{ConnectionRegistry, ForeignKeys};
use jnana_db::alter::{AlterPlan, ApplyEvent, ApplyOutcome, ApplyReport, CheckAnswer, DraftCheck, KeyTarget, NotStarted, StepState, TableSchema};
use jnana_db::{CancelError, CancelPath, CancelUnavailable, CancelledBy, Closing, Connection, MetaError, MetaRequest, RunCancel, RunRequest, RunSource};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use uuid::Uuid;

/// Something that will come.
pub(super) type Answer<T> = Pin<Box<dyn Future<Output = T>>>;
pub(super) type Read<T> = Answer<Result<Arc<T>, MetaError>>;

/// A plan on its way.
pub(super) struct Running {
    pub events: UnboundedReceiver<ApplyEvent>,
    pub report: Answer<ApplyReport>,
    /// The user's Stop.
    pub stop: StopRun,
}

/// The user's Stop: `None` while nothing has been sent, so that no report
/// needs waiting for; else the words of a Stop that stopped nothing (this
/// user may not cancel, say), once the server is known.
pub(super) type StopRun = Rc<dyn Fn(&mut App) -> Option<Answer<Option<String>>>>;

/// The reads are `None` while there is no session to read on.
pub(super) trait Server {
    fn connected(&self, connection: Uuid, cx: &App) -> bool;
    /// What to say where this connection can't stop a statement.
    fn cancel_unavailable(&self, connection: Uuid, cx: &App) -> Option<(String, Vec<String>)>;
    fn table(&self, connection: Uuid, schema: &str, name: &str, cx: &App) -> Option<Read<TableSchema>>;
    fn new_table(&self, connection: Uuid, schema: &str, cx: &App) -> Option<Read<TableSchema>>;
    fn key_targets(&self, connection: Uuid, cx: &App) -> Option<Read<Vec<KeyTarget>>>;
    /// Whether something in `schema` already has this name.
    fn name_taken(&self, connection: Uuid, schema: &str, name: &str, cx: &App) -> Option<Answer<Result<bool, MetaError>>>;
    fn check(&self, connection: Uuid, check: &DraftCheck, cx: &App) -> Option<Read<CheckAnswer>>;
    /// Runs `plan` for `tab`, known in Activity and History by `title`.
    fn apply(&self, connection: Uuid, plan: AlterPlan, tab: EntityId, title: SharedString, cx: &mut App) -> Running;
}

/// The words of a Cancel that stopped nothing yet. `commits_itself`: each
/// statement commits as it runs, so closing the connection undoes nothing
/// and may not even end it.
pub(super) fn stop_words(refused: CancelError, commits_itself: bool) -> Option<String> {
    use CancelError as E;
    match refused {
        E::Refused { why, .. } if commits_itself => {
            let said = E::Refused { why, costs: Closing::Nothing }.naming("Cancel");
            Some(format!("{said} The statement may still run on the server after that."))
        }
        E::Unreached { .. } if commits_itself => {
            let said = E::Unreached { costs: Closing::Nothing }.naming("Cancel");
            Some(format!("{said} The statement may still run on the server after that."))
        }
        refused @ (E::Refused { .. } | E::Unreached { .. } | E::NotTaken(_) | E::PersonOnly(_) | E::TooSoon { first: true, .. }) => {
            Some(refused.naming("Cancel"))
        }
        _ => None,
    }
}

/// The connections of the window.
pub(super) struct Live;

fn session(connection: Uuid, cx: &App) -> Option<Arc<Connection>> {
    let registry = ConnectionRegistry::global(cx).read(cx);
    if registry.is_lost(connection) {
        return None;
    }
    registry.connection(connection)
}

impl Server for Live {
    fn connected(&self, connection: Uuid, cx: &App) -> bool {
        session(connection, cx).is_some()
    }

    fn cancel_unavailable(&self, connection: Uuid, cx: &App) -> Option<(String, Vec<String>)> {
        let registry = ConnectionRegistry::global(cx).read(cx);
        match &registry.capabilities(connection)?.cancel {
            // Tried again at the next Stop.
            CancelPath::Unavailable(CancelUnavailable::LaneFailed { .. }) => None,
            CancelPath::Unavailable(why) => Some(why.copy(&registry.profile(connection)?.display_name())),
            _ => None,
        }
    }

    fn table(&self, connection: Uuid, schema: &str, name: &str, cx: &App) -> Option<Read<TableSchema>> {
        let ticket = session(connection, cx)?.table_schema(schema, name, MetaRequest::now(None).fresh());
        Some(Box::pin(ticket))
    }

    fn new_table(&self, connection: Uuid, schema: &str, cx: &App) -> Option<Read<TableSchema>> {
        let ticket = session(connection, cx)?.new_table_schema(schema, MetaRequest::now(None).fresh());
        Some(Box::pin(ticket))
    }

    fn key_targets(&self, connection: Uuid, cx: &App) -> Option<Read<Vec<KeyTarget>>> {
        let ticket = session(connection, cx)?.key_targets(None, MetaRequest::soon());
        Some(Box::pin(ticket))
    }

    fn name_taken(&self, connection: Uuid, schema: &str, name: &str, cx: &App) -> Option<Answer<Result<bool, MetaError>>> {
        let ticket = session(connection, cx)?.table_name_taken(schema, name, MetaRequest::now(None).fresh());
        Some(Box::pin(ticket))
    }

    fn check(&self, connection: Uuid, check: &DraftCheck, cx: &App) -> Option<Read<CheckAnswer>> {
        let ticket = session(connection, cx)?.draft_check(check, MetaRequest::soon().fresh());
        Some(Box::pin(ticket))
    }

    fn apply(&self, connection: Uuid, plan: AlterPlan, tab: EntityId, title: SharedString, cx: &mut App) -> Running {
        let (events_in, events) = unbounded_channel();
        let asked = Rc::new(Cell::new(false));
        let cancel: Rc<RefCell<Option<RunCancel>>> = Rc::default();
        let registry = ConnectionRegistry::global(cx);
        let acquire = registry.update(cx, |registry, _| registry.acquire(tab, connection, title.clone()));
        let pool = registry.read(cx).connection(connection);
        let commits_itself = !plan.all_or_nothing;
        let steps = plan.steps.len();
        // The keys the other tabs hold are of the table as it was.
        let keys = ForeignKeys::global(cx);
        let (stop_asked, stop_cancel) = (asked.clone(), cancel.clone());
        let report = Box::pin(async move {
            let ended = |outcome| ApplyReport { outcome, steps: vec![StepState::NotRun; steps], left_over: None };
            let refused = |why: String| ended(ApplyOutcome::NotStarted(NotStarted::Refused(why)));
            let (Some(pool), Ok(acquire)) = (pool, acquire) else { return refused("Not connected.".into()) };
            let lease = match acquire.await {
                Ok(lease) => lease,
                Err(why) => return refused(why.to_string()),
            };
            if asked.get() {
                return ended(ApplyOutcome::NotStarted(NotStarted::Stopped));
            }
            let request = RunRequest { tab: Some(tab.as_u64()), source: Some(RunSource::QueryTab { title: title.to_string() }), ..RunRequest::default() };
            let (handle, done) = pool.apply_alter(&lease, plan, request, events_in);
            *cancel.borrow_mut() = Some(handle.canceller());
            let report = done.await;
            drop((handle, lease));
            report.unwrap_or_else(|_| ended(ApplyOutcome::Unknown { message: "The run ended without an answer.".into() }))
        });
        let stop: StopRun = Rc::new(move |cx: &mut App| {
            stop_asked.set(true);
            let cancel = stop_cancel.borrow().clone()?;
            let press = jnana_db::StopPress::now();
            let request = jnana_ui::on_tokio(cx, press.carried(async move { cancel.cancel_by(CancelledBy::User).await }));
            let said: Answer<Option<String>> = Box::pin(async move { request.await.err().and_then(|refused| stop_words(refused, commits_itself)) });
            Some(said)
        });
        keys.update(cx, |keys, cx| keys.forget(connection, cx));
        Running { events, report, stop }
    }
}
