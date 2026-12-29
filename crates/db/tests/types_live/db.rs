//! The one session every statement of the check runs in, through the calls a
//! query tab makes, committed or rolled back before the next.
//!
//! Not here: edits (`write`), metadata reads (`read`).

use std::sync::Arc;
use std::time::Duration;

use jnana_db::{ActivityLog, Connection, ConnectionProfile, Gated, Outcome, ResultSet, RunRequest, SessionId, UserSession};

const STEP: Duration = Duration::from_secs(60);
const ROW_LIMIT: usize = 10_000;

pub struct Db {
    pub conn: Arc<Connection>,
}

impl Db {
    pub async fn connect(profile: ConnectionProfile) -> Db {
        let conn = tokio::time::timeout(STEP, Connection::open(profile, ActivityLog::default()))
            .await
            .expect("connect: no answer")
            .expect("connect");
        Db { conn }
    }

    pub fn session(&self) -> Arc<UserSession> {
        self.conn.session(SessionId::FIRST).expect("the first session is open")
    }

    /// Runs one statement (or a script) as typed, saying yes to the gate.
    /// The last result's rows (none for a count), or the first error.
    pub async fn run(&self, sql: &str) -> Result<ResultSet, String> {
        let session = self.session();
        let mut request = RunRequest::default();
        let results = loop {
            let (handle, done) = session.start_script(sql, ROW_LIMIT, request);
            let answer = tokio::time::timeout(STEP, done).await.map_err(|_| "no answer".to_string())?;
            drop(handle);
            match answer.map_err(|_| "the run was dropped".to_string())? {
                Gated::Ran(results) => break results,
                Gated::NeedsConfirmation(c) => request = RunRequest::with_token(Some(c.token)),
                Gated::Refused(r) => return Err(format!("refused: {r}")),
            }
        };
        let mut rows = ResultSet::default();
        let mut failed = None;
        for r in results {
            match r.outcome {
                Outcome::Rows(rs) => rows = rs,
                Outcome::Affected(_) => {}
                Outcome::Error(e) | Outcome::Unknown(e) => {
                    failed.get_or_insert(e);
                }
            }
        }
        self.settle(failed.is_none()).await;
        match failed {
            Some(e) => Err(e.lines().next().unwrap_or_default().to_string()),
            None => Ok(rows),
        }
    }

    /// Every write waits for COMMIT: ends what is open, if anything.
    async fn settle(&self, ok: bool) {
        let session = self.session();
        let Some(txn) = session.snapshot().txn else { return };
        if ok {
            let _ = session.commit(txn.id).await;
        } else {
            let _ = session.rollback(txn.id).await;
        }
    }

    /// The first cell of each row.
    pub async fn column(&self, sql: &str) -> Result<Vec<String>, String> {
        let rs = self.run(sql).await?;
        Ok((0..rs.row_count()).map(|r| rs.cell(r, 0).unwrap_or_default().to_string()).collect())
    }
}
