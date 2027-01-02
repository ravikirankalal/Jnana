//! What a `CALL` or a compound statement changed, as far as MySQL and
//! MariaDB tell: the rows it returns are what it read, and its closing count
//! is one statement's, not all of them.
//!
//! MariaDB counts, per session, the rows written, updated and deleted
//! outside the server's own internal temporary tables (a temporary table of
//! the user's counts), so reading that before and after says whether
//! anything changed. MySQL counts the internal ones in with them: there it
//! can't be known.
//!
//! Not here: what the transaction does with the answer (`session.rs`).

use super::*;

/// What the statement changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Changed {
    Nothing,
    /// The server's count is the whole of it.
    Counted(u64),
    /// Something may have changed; there is no true number to give.
    Uncounted,
}

impl Changed {
    /// `wrote`: the rows MariaDB wrote while it ran (`None`: not known).
    /// `outcome`: what the server answered; a count stands only when it
    /// answers for every row written.
    pub(super) fn of(wrote: Option<u64>, outcome: &StreamOutcome) -> Self {
        match (wrote, outcome) {
            (Some(0), _) => Changed::Nothing,
            (Some(rows), StreamOutcome::Affected(n)) if rows == *n => Changed::Counted(rows),
            _ => Changed::Uncounted,
        }
    }

    /// Takes out of what is shown a count where nothing was changed (a
    /// `SELECT … INTO` leaves one), and returns what to say where the count
    /// shown isn't all of it.
    pub(super) fn correct(self, mariadb: bool, outcome: &mut StreamOutcome, sink: &mut stream::Sink<'_>) -> Option<&'static str> {
        match self {
            Changed::Counted(_) => None,
            Changed::Nothing => {
                if let StreamOutcome::Affected(n) = outcome {
                    *n = 0;
                }
                for more in sink.more_mut() {
                    if let stream::MoreResult::Affected(n) = more {
                        *n = 0;
                    }
                }
                None
            }
            Changed::Uncounted => (mariadb && matches!(outcome, StreamOutcome::Affected(_)))
                .then_some("The server's count is one statement's only, not every row this changed."),
        }
    }
}

impl UserSession {
    /// The rows this MariaDB session has written, updated and deleted outside
    /// internal temporary tables; `None` when it couldn't be read.
    pub(super) async fn rows_written(&self) -> Option<u64> {
        let rows = self
            .session_rows("SHOW SESSION STATUS WHERE Variable_name IN ('Handler_write', 'Handler_update', 'Handler_delete')")
            .await
            .ok()?;
        (rows.row_count() == 3).then_some(())?;
        (0..rows.row_count()).map(|i| rows.cell(i, 1)?.parse::<u64>().ok()).sum()
    }
}
