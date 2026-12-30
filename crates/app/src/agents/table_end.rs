//! What `table_commit` / `table_rollback` answer (docs/PHASE32.md section
//! 8).
//!
//! Not here: whether they may (the transaction must be all the agent's,
//! `jnana_query`), the transaction itself (`jnana_db`).

use jnana_db::{EditFailure, EditFailureKind};
use serde_json::{Value, json};

/// What `table_review` answers now that it is gone.
pub const REVIEW_REMOVED: &str = "table_review no longer exists in Jnana: table_edit runs after the write card, and table_commit or table_rollback ends your own transaction. Nothing was run.";

const NOT_ONLY_YOURS: &str = "This transaction is not only yours, so the user commits or rolls back. Nothing was run.";
const ENDED: &str = "The transaction had already ended, so nothing was run now. tab_state says how it stands.";

/// The answer when the transaction is not only the agent's.
pub fn not_yours() -> Value {
    json!({ "status": "not_run", "message": NOT_ONLY_YOURS, "waits_for_user": true, "next": "wait_transaction" })
}

/// What `table_commit` (`commit`) or `table_rollback` answers for how the
/// session's call ended.
pub fn end_answer(commit: bool, result: Result<(), &EditFailure>) -> Value {
    let Err(failure) = result else {
        return json!({ "status": if commit { "committed" } else { "rolled_back" } });
    };
    match failure.kind {
        EditFailureKind::CommitUnknown => json!({ "status": "unknown", "message": format!("{} It may or may not be committed: read the rows before sending anything again.", failure.error) }),
        EditFailureKind::NotRun => json!({ "status": "not_run", "message": failure.error }),
        // Someone else may have committed it: never "nothing is changed".
        EditFailureKind::Ended => json!({ "status": "not_run", "message": ENDED }),
        _ if commit => json!({ "status": "commit_failed", "rolled_back": true, "message": format!("{} Everything was rolled back; nothing is changed.", failure.error) }),
        _ => json!({ "status": "rolled_back", "message": failure.error }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_commit_never_reads_as_done_when_it_was_not() {
        let failed = |kind| EditFailure { kind, error: "server words".into(), change: None, end: None };
        assert_eq!(end_answer(true, Ok(()))["status"], "committed");
        assert_eq!(end_answer(true, Err(&failed(EditFailureKind::CommitRefused)))["status"], "commit_failed");
        assert_eq!(end_answer(true, Err(&failed(EditFailureKind::CommitUnknown)))["status"], "unknown");
        assert_eq!(end_answer(true, Err(&failed(EditFailureKind::Ended)))["status"], "not_run");
        assert_eq!(end_answer(false, Err(&failed(EditFailureKind::ConnectionLost)))["status"], "rolled_back");
    }
}
