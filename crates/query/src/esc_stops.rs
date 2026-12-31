//! Whether Esc may stop a COMMIT or ROLLBACK under way, and what the screen
//! says of it: one answer, asked by the key and by the words, for the grid's
//! and the Commit bar's alike, so that they can't part.
//!
//! Not here: the clocks that move it on and the cancel itself (the grid's
//! `edit_driver`, `txn`), when the database gives up a wait (`jnana_db`).

/// What is said once Oracle's break has gone unanswered, also of a run.
pub(crate) const UNANSWERED_BREAK: &str =
    "The server hasn’t answered the cancel; it may still be rolling back. Closing doesn’t make that faster. Esc again stops waiting.";

/// What stands where the person looks after a Stop answered with `now`,
/// `before` being what stood there: a press that didn't count is added to the
/// cost told, never put in its place.
pub(crate) fn told(before: Option<&str>, now: String) -> String {
    match before {
        Some(cost) if now.starts_with(jnana_db::PRESS_NOT_COUNTED) && !cost.contains(jnana_db::PRESS_NOT_COUNTED) => format!("{cost} {now}"),
        _ => now,
    }
}

/// Where one end under way stands for Esc.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum EscStops {
    /// Too briefly under way: the key is taken and ignored
    /// ([`jnana_db::limits::STOP_END`]).
    #[default]
    NotYet,
    /// Esc cancels, and the wait ends.
    Now,
    /// This user may not cancel: the first Esc only says so, the next ends
    /// the wait.
    Informs,
    /// Oracle: Esc sends the break, which by itself ends no wait, so nothing
    /// is said of it.
    Break,
    /// The break is out ([`jnana_db::limits::BREAK_ANSWER`]).
    BreakOut,
    /// It went unanswered: Esc ends the wait.
    Unanswered,
}

impl EscStops {
    /// It has been under way long enough. `breaks`: its cancel is Oracle's
    /// break.
    /// `informs`: the server can't be told to cancel.
    pub(crate) fn waited(&mut self, breaks: bool, informs: bool) {
        *self = match (breaks, informs) {
            (true, _) => Self::Break,
            (false, true) => Self::Informs,
            (false, false) => Self::Now,
        };
    }

    /// Esc: whether to send the stop now.
    pub(crate) fn press(&mut self) -> bool {
        match self {
            Self::Now | Self::Unanswered => true,
            Self::Informs => {
                *self = Self::Now;
                true
            }
            Self::Break => {
                *self = Self::BreakOut;
                true
            }
            Self::NotYet | Self::BreakOut => false,
        }
    }

    /// The break couldn't be sent: no clock runs for it, so Esc counts
    /// again.
    pub(crate) fn break_failed(&mut self) {
        if *self == Self::BreakOut {
            *self = Self::Unanswered;
        }
    }

    /// The break has had its time.
    pub(crate) fn break_unanswered(&mut self) {
        if *self == Self::BreakOut {
            *self = Self::Unanswered;
        }
    }

    /// What the screen says: that Esc would end the wait, only while it
    /// would, or that the break is out.
    pub(crate) fn words(self) -> Option<&'static str> {
        match self {
            Self::Now => Some("Esc stops waiting"),
            Self::Informs => Some("Esc says why this can’t be cancelled"),
            Self::BreakOut => Some("Cancel sent; waiting for the server."),
            Self::Unanswered => Some(UNANSWERED_BREAK),
            Self::NotYet | Self::Break => None,
        }
    }
}
