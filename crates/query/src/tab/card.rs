//! An agent's file run that the user allowed on an approval card sends only
//! the statements that card showed: once the file holds something else,
//! nothing of the run is sent, and the tab says so.
//!
//! Not here: the card and the agent's answer (the app), or the check a file
//! run makes after the tab's own question (`run.rs`).

use jnana_db::Engine;
use jnana_db::sql::split_statements;

use super::not_sent::Unsent;
use super::*;

/// The statements an approval card was shown for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardSql {
    /// The one statement (1-based) asked to run; `None`: the whole file.
    statement: Option<usize>,
    engine: Engine,
    shown: Vec<String>,
}

impl CardSql {
    /// What `text` held when the card was raised.
    pub fn new(text: &str, statement: Option<usize>, engine: Engine) -> Self {
        Self { statement, engine, shown: chosen(text, statement, engine) }
    }

    /// Whether `text` would send the same statements.
    fn holds(&self, text: &str) -> bool {
        chosen(text, self.statement, self.engine) == self.shown
    }
}

/// The statements a run of `text` sends, without the `-- jnana:` name lines
/// (Jnana writes those between the card and the run).
fn chosen(text: &str, statement: Option<usize>, engine: Engine) -> Vec<String> {
    split_statements(text, engine)
        .iter()
        .enumerate()
        .filter(|(i, _)| statement.is_none_or(|n| n == i + 1))
        .map(|(_, s)| s.lines().filter(|l| !l.trim_start().starts_with("-- jnana:")).collect::<Vec<_>>().join("\n").trim().to_string())
        .collect()
}

impl QueryTab {
    /// An agent's run builds on transaction `txn`: the session refuses its
    /// first part once that one is gone ([`jnana_db::RunRequest::needs_txn`]),
    /// and the part takes it with it. `None` once the run is over. Forgets
    /// the last run's refusal.
    pub fn set_needs_txn(&mut self, txn: Option<jnana_db::TxnId>) {
        self.needs_txn = txn;
        self.txn_gone = false;
    }

    /// Whether the session refused a part of that run for it.
    pub fn txn_gone(&self) -> bool {
        self.txn_gone
    }

    /// The next run is one the user allowed for `card` (`None`: no card).
    pub fn hold_to_card(&mut self, card: Option<CardSql>) {
        self.card = card;
        self.off_card = false;
    }

    /// Whether the last run held to a card was not sent because the file
    /// changed.
    pub fn off_card(&self) -> bool {
        self.off_card
    }

    /// Asked as the last thing before a run is sent: when the file no longer
    /// holds what the card showed, nothing is sent and the user is told why.
    pub fn refuse_off_card(&mut self, cx: &mut Context<Self>) -> bool {
        let text = self.editor.read(cx).value().to_string();
        if self.card.as_ref().is_none_or(|card| card.holds(&text)) {
            return false;
        }
        self.card = None;
        self.off_card = true;
        self.next_run_reason = None;
        self.next_run_source = None;
        self.preconfirmed = None;
        self.pending = None;
        self.append_outputs = false;
        self.confirm_stop = None;
        self.confirm_lease = None;
        self.stmt_offset = 0;
        let title = "Not run: the file changed";
        let why = "The file changed while the approval card waited, so it no longer holds what you allowed: nothing more of this run was sent.";
        self.messages = vec![Message::new(Tone::Info, title, Some(why.to_string()))];
        self.push_not_sent(not_sent::file_changed(title, why), cx);
        self.end_sqlplus(Some(Unsent::Stopped), cx);
        cx.emit(QueryTabEvent::RunningChanged);
        cx.notify();
        true
    }
}
