//! Stops that arrive while an agent's statement is on its way here: after the
//! user's Allow (or with none needed) and before the run starts. The app
//! notes how many there were when the call began and sends nothing if
//! another came.
//!
//! Not here: cancelling a statement that runs (`launch`), ending a code run
//! (`code_run`), keeping a handed-over statement off the wire (`jnana_db`).

use gpui_kit::Context;

use super::TerminalTab;
use super::approval::decided;
use super::code_run::of_run;

/// A kept-back statement's margin.
const HALTED_WORD: &str = "Not run · stopped";
const LOST_WORD: &str = "Not run · earlier changes were rolled back";
const USERS_WORD: &str = "Not run · the open transaction is yours";

impl TerminalTab {
    /// How many stops of an agent's sending there have been.
    pub fn agent_halts(&self) -> u64 {
        self.collab.halts
    }

    /// An agent's statement was let through and will be run in a moment:
    /// Esc stops it until it is.
    pub fn expect_agent_send(&mut self) {
        self.collab.send_pending = true;
    }

    /// Whether an agent's statement is on its way here.
    pub fn agent_send_pending(&self) -> bool {
        self.collab.send_pending
    }

    /// The call that expected to send is over (sent, or kept back).
    pub fn agent_send_ended(&mut self) {
        self.collab.send_pending = false;
    }

    /// A stop: whatever of an agent's is on its way here is not sent.
    pub fn halt_agent_send(&mut self) {
        self.collab.halts += 1;
        if std::mem::take(&mut self.collab.send_pending) {
            self.collab.line = None;
            // The card's "Allowed" is this statement's, never the next's.
            self.collab.pending_decided = None;
            self.collab.approved_code_run = None;
        }
    }

    /// The agent's statement a stop kept back, on its own block in the
    /// transcript: what was asked, and that it did not run. `guest`: the
    /// agent in your own terminal.
    pub fn record_halted(&mut self, guest: Option<&str>, sql: &str, reason: &str, step: Option<u32>, cx: &mut Context<Self>) {
        let code_run = self.collab.code_run.clone();
        let guest = guest.filter(|_| self.agent.is_none()).map(str::to_string);
        self.push_unrun_block(guest, sql, None, reason.to_string(), step, code_run, decided(HALTED_WORD), cx);
        cx.notify();
    }

    /// Whether the session refused block `block` because the transaction it
    /// builds on was gone.
    pub fn txn_gone(&self, block: u64) -> bool {
        self.collab.txn_gone == Some(block)
    }

    /// The agent's statement not sent because its earlier writes were rolled
    /// back behind it, on its own block (`guest` as above).
    pub fn record_lost(&mut self, guest: Option<&str>, sql: &str, reason: &str, step: Option<u32>, cx: &mut Context<Self>) {
        let code_run = self.collab.code_run.clone();
        let guest = guest.filter(|_| self.agent.is_none()).map(str::to_string);
        self.push_unrun_block(guest, sql, None, reason.to_string(), step, code_run, decided(LOST_WORD), cx);
        self.drop_kept_line();
        cx.notify();
    }

    /// The agent's input not sent because it would end, or take back part
    /// of, the user's own open transaction, on its own block (`guest` as
    /// above).
    pub fn record_users_txn(&mut self, guest: Option<&str>, sql: &str, reason: &str, step: Option<u32>, cx: &mut Context<Self>) {
        let code_run = self.collab.code_run.clone();
        let guest = guest.filter(|_| self.agent.is_none()).map(str::to_string);
        self.push_unrun_block(guest, sql, None, reason.to_string(), step, code_run, decided(USERS_WORD), cx);
        self.drop_kept_line();
        cx.notify();
    }

    /// A statement kept back doesn't stay typed at the prompt as the
    /// agent's next input: its block says it did not run.
    fn drop_kept_line(&mut self) {
        self.collab.line = None;
        // The card's "Allowed" was this statement's, never the next's.
        self.collab.pending_decided = None;
        self.collab.approved_code_run = None;
    }

    /// The block whose statement code run `run` has sent here and that has
    /// not ended: stopping it cannot say it did not run.
    pub fn sent_of_run(&self, run: &str) -> Option<u64> {
        let block = self.running.as_ref().filter(|r| r.sent.is_some())?.block;
        of_run(self.block_code_run(block), run).then_some(block)
    }

    /// Whether block `block`, stopped, ended with an outcome nobody knows.
    pub fn outcome_unknown(&self, block: u64) -> bool {
        self.collab.unknown_block == Some(block)
    }

    /// The statements of block `block`'s input that a stop left unsent.
    pub fn stopped_left(&self, block: u64) -> Vec<String> {
        self.collab.stopped_left.as_ref().filter(|(id, _)| *id == block).map(|(_, left)| left.clone()).unwrap_or_default()
    }

    /// The statement in the user's prompt that waits for their Run, when
    /// one does.
    pub fn waiting_ask_sql(&self) -> Option<String> {
        self.collab.ask.as_ref().map(|a| a.asked.clone())
    }
}
