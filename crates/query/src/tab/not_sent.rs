//! What the query tab has to say that never reached a server (phase 23).
//!
//! Messages goes, and what the server said moves under the run that
//! produced it. But a good half of what Messages carried was never sent at
//! all — "Nothing to run", a connect that failed, a gate refusal, the
//! statements after a cancelled confirmation, a commit lost with its
//! session. Those have no run row to hide under, and dropping them would
//! leave the user told nothing.
//!
//! So the tab keeps its own rows, and its Activity shows them as blocks
//! among the statements ([`super::log_ui`]): Jnana's words, the statement
//! that wasn't sent muted, the fixed outcome "Not sent" (or "Not run"), no
//! duration and no row count. They are **never** written to the
//! [`jnana_connections::StatementLog`]: that log is every statement Jnana
//! *sent*, and a row there for something unsent would claim what never
//! happened.
//!
//! The list here is the newest run's (cleared with the run's messages, and
//! what an agent is told); a row of an earlier run stays in Activity's
//! history ([`super::log`]).

use gpui_kit::{Context, SharedString};
use jnana_connections::StatementLog;
use jnana_db::Speaker;
use jnana_ui::AppIcon;
use jnana_ui::system::{NoteTone, TxnEnding};

use super::QueryTab;

/// The link at the end of a row's sentence, where one helps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Act {
    /// Open a fresh session and send the run again.
    ReconnectAndRun,
    /// Open a fresh session; the user runs again when ready.
    Reconnect,
}

impl Act {
    pub(super) fn parts(self) -> (&'static str, AppIcon, &'static str) {
        match self {
            Act::ReconnectAndRun => ("not-sent-reconnect-run", AppIcon::Reconnect, "Reconnect and run again"),
            Act::Reconnect => ("not-sent-reconnect", AppIcon::Reconnect, "Reconnect"),
        }
    }

    /// Whether it sends the run again once the session is open.
    pub(super) fn runs_again(self) -> bool {
        matches!(self, Act::ReconnectAndRun)
    }
}

/// Why statements of a file were never sent, for [`QueryTab::list_unsent`].
/// The two differ in more than wording: one is a run that stopped, the
/// other a run still going that the agent stopped waiting for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unsent {
    /// A statement failed, so the run stopped there.
    Failed,
    /// Jnana refused a statement, so the run stopped there.
    Refused,
    /// The run stopped at a confirmation nobody answered yes to.
    Confirmation,
    /// Jnana never reached the server, so nothing in the run was sent.
    Connect,
    /// Someone stopped the run — the user, an agent, Jnana quitting.
    Stopped,
    /// `wait_ms` ran out. Nothing failed and nothing stopped: `running`
    /// (0-based) is still going on the server, and Jnana never sent the
    /// rest of the file.
    StoppedWaiting { running: usize },
}

impl Unsent {
    /// Why each statement behind it never went. The panel says the same
    /// thing the agent's `not_run` says, in the same words: QA 24 found the
    /// two describing one event differently, which leaves whoever compares
    /// them unable to tell whether they are about the same run.
    ///
    /// All six sentences are the user's wording, approved in phase 23
    /// (the first five after QA 24). Change them only on their say-so.
    ///
    /// Public so a caller can compare the panel's reason with the agent's
    /// by *value* rather than by hunting for keywords in the text: the
    /// wording is the user's and may be reworded, and a keyword test would
    /// then pass or fail for reasons that have nothing to do with the two
    /// accounts agreeing.
    pub fn sentence(self) -> &'static str {
        match self {
            Unsent::Failed => "Not sent: an earlier statement failed, so the run stopped there.",
            Unsent::Refused => "Not sent: an earlier statement was refused, so the run stopped there.",
            Unsent::Confirmation => "Not sent: the run stopped at a confirmation before its turn.",
            // It matches the agent's own "Jnana couldn't connect, so
            // nothing in this run was sent", which QA 24 found the panel
            // contradicting with "the run was stopped before its turn" —
            // nothing stopped it; it never began.
            Unsent::Connect => "Not sent: Jnana couldn’t connect, so nothing in this run was sent.",
            Unsent::Stopped => "Not sent: the run was stopped before its turn.",
            Unsent::StoppedWaiting { .. } => "Not sent: the agent stopped waiting before its turn.",
        }
    }
}

/// One of the tab's panel rows, as the agent is told it (phase 23, QA 24).
/// The agent reads what the user reads, in the same words: a reply built
/// from anything else can drift from the screen, and then neither of them
/// can tell whether they are talking about the same run.
///
/// `key` names the kind of row rather than its text, so a caller can tell a
/// connect failure from a refusal without matching on a sentence that the
/// user may yet reword.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotSentNote {
    pub key: String,
    pub title: String,
    pub sentence: String,
    pub not_run: bool,
}

/// What the row is: Jnana's words about something unsent, or a
/// transaction's own end (phase 23). A transaction row is never "Not sent":
/// its ending is the one thing that certainly happened, and the writes it
/// undid were sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RowKind {
    NotSent,
    Txn(TxnEnding),
}

/// One of the tab's own rows.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct NotSentRow {
    pub kind: RowKind,
    pub tone: NoteTone,
    /// Jnana's heading ("Couldn't connect", "Nothing to run").
    pub title: SharedString,
    /// The statement that wasn't sent, when there is one.
    pub statement: Option<SharedString>,
    /// What happened, in Jnana's words.
    pub sentence: SharedString,
    pub act: Option<Act>,
    /// Its outcome reads "Not run" (a statement that was waiting its turn)
    /// rather than "Not sent".
    pub not_run: bool,
    /// Rows of one kind replace each other instead of piling up, so
    /// "Reconnecting…" becomes "Reconnected" on the same row.
    pub key: SharedString,
    /// The statement log's last entry when the row was written: where its
    /// block sits in Activity.
    pub anchor: u64,
    /// When it was written ("14:30:21").
    pub at: SharedString,
}

impl NotSentRow {
    pub fn new(key: impl Into<SharedString>, tone: NoteTone, title: impl Into<SharedString>, sentence: impl Into<SharedString>) -> Self {
        Self {
            kind: RowKind::NotSent,
            tone,
            title: title.into(),
            statement: None,
            sentence: sentence.into(),
            act: None,
            not_run: false,
            key: key.into(),
            anchor: 0,
            at: SharedString::default(),
        }
    }

    /// A transaction's own end — never "Not sent": its ending is the one
    /// thing that certainly happened, and the writes it undid *were* sent.
    pub fn txn(key: impl Into<SharedString>, ending: TxnEnding, title: impl Into<SharedString>, sentence: impl Into<SharedString>) -> Self {
        let tone = match ending {
            TxnEnding::Committed | TxnEnding::RolledBackByYou => NoteTone::Info,
            TxnEnding::RolledBack => NoteTone::Error,
            // Nothing is known lost, so not Error; the user still has to go
            // and check their data, so not quiet news either.
            TxnEnding::Unknown => NoteTone::Warning,
        };
        Self { kind: RowKind::Txn(ending), ..Self::new(key, tone, title, sentence) }
    }

    pub fn statement(mut self, sql: Option<String>) -> Self {
        self.statement = sql.map(SharedString::from).filter(|s| !s.trim().is_empty());
        self
    }

    pub fn act(mut self, act: Act) -> Self {
        self.act = Some(act);
        self
    }

    pub fn not_run(mut self) -> Self {
        self.not_run = true;
        self
    }
}

impl QueryTab {
    /// Turns a "Reconnecting…" row into what happened, once the connect of
    /// `id` has ended: a run that no longer waits for it (stopped, the tab
    /// put away) leaves nothing else to do so.
    pub(super) fn settle_reconnecting(&mut self, id: uuid::Uuid, cx: &mut Context<Self>) {
        if self.connection(cx) != Some(id) || !self.not_sent.iter().any(|r| r.key.as_ref() == "connect" && r.title.as_ref() == RECONNECTING) {
            return;
        }
        let registry = jnana_connections::ConnectionRegistry::global(cx).read(cx);
        let row = match registry.status(id) {
            jnana_connections::ConnStatus::Connecting => return,
            jnana_connections::ConnStatus::Connected => Some(NotSentRow::new("connect", NoteTone::Info, "Reconnected", "A new session is open.")),
            jnana_connections::ConnStatus::Failed(e) => Some(from_driver("Reconnect failed", registry.failed_by(id), &e)),
            // Cancelled: there is nothing to say of it.
            jnana_connections::ConnStatus::Idle => None,
        };
        match row {
            Some(row) => self.add_not_sent(row, false, cx),
            None => self.not_sent.retain(|r| r.key.as_ref() != "connect"),
        }
        cx.notify();
    }

    /// Adds one of the tab's own rows, newest first. A row replaces the one
    /// with its key rather than joining it, so a state that moves on
    /// ("Reconnecting…" → "Reconnected") stays one row.
    pub(super) fn push_not_sent(&mut self, row: NotSentRow, cx: &mut Context<Self>) {
        self.add_not_sent(row, true, cx);
    }

    /// [`Self::push_not_sent`], saying whether Activity comes forward on
    /// it. Everything that went wrong brings it forward, so the user is told
    /// without having to look (never off the tab they are on for an agent's
    /// run); what they asked for and got (a commit) is recorded without
    /// interrupting them.
    pub(super) fn add_not_sent(&mut self, mut row: NotSentRow, open: bool, cx: &mut Context<Self>) {
        // A table tab says what its load ran into in place of the grid
        // (TT12); these rows are the query tab's answer.
        if self.is_table_tab() {
            return;
        }
        self.place_row(&mut row, cx);
        match self.not_sent.iter().position(|r| r.key == row.key) {
            Some(at) => self.not_sent[at] = row,
            None => self.not_sent.insert(0, row),
        }
        if open && self.run_by.is_none() {
            self.front_activity(cx);
            // The user's own run is read at the foot, wherever the view was.
            self.log.to_foot();
        }
        cx.notify();
    }

    /// Where the row sits in Activity, and when it was written.
    fn place_row(&mut self, row: &mut NotSentRow, cx: &gpui_kit::App) {
        row.anchor = StatementLog::try_global(cx).map_or(0, |log| log.read(cx).activity().last_seq());
        row.at = chrono::Local::now().format("%H:%M:%S").to_string().into();
    }

    /// Clears them (a new run starts, as `messages` is cleared); Activity
    /// keeps them.
    pub(super) fn clear_not_sent(&mut self) {
        let rows: Vec<_> = self.not_sent.drain(..).collect();
        self.log.archive(rows);
    }

    /// The text of statement `ix` (0-based) as the editor holds it.
    pub(super) fn statement_sql(&self, ix: usize, cx: &gpui_kit::App) -> Option<String> {
        let text = self.editor.read(cx).value().to_string();
        self.statements.get(ix).and_then(|s| text.get(s.range().clone())).map(str::to_string)
    }

    /// One "Not run" row per statement that was still waiting its turn when
    /// the run stopped at statement `after` (0-based), in the file's order,
    /// under the row that says why. A count alone would leave the user to
    /// work out which statements those were.
    /// Lists statements of this tab's file that were **never sent**, for a
    /// caller that knows about some the tab does not (phase 23).
    ///
    /// `run_file` splits a file into parts and sends them one at a time. The
    /// tab only ever sees the part it was running, so when an early part
    /// stops the run the tab lists that part's remainder and nothing else —
    /// the statements in the parts never sent are the agent's knowledge
    /// alone. This is how they reach the panel, so the user's account of a
    /// stopped run is as complete as the agent's.
    ///
    /// Safe to call after [`Self::complete_run`] has written its own rows:
    /// every row is keyed by statement number, so one both paths know about
    /// is replaced rather than repeated, and the list is drawn in statement
    /// order whichever path wrote each row.
    ///
    /// `after` is the 0-based statement the list starts after; `rest` is how
    /// many follow it.
    /// The tab's own panel rows, in the order the panel shows them, so an
    /// agent's answer can carry what the user is looking at rather than a
    /// second account assembled elsewhere (QA 24: a connect failure left
    /// the agent with the driver's line alone while the panel said what had
    /// not been sent).
    pub fn not_sent_notes(&self) -> Vec<NotSentNote> {
        self.not_sent
            .iter()
            .map(|r| NotSentNote {
                key: r.key.to_string(),
                title: r.title.to_string(),
                sentence: r.sentence.to_string(),
                not_run: r.not_run,
            })
            .collect()
    }

    pub fn list_unsent(&mut self, after: usize, rest: usize, why: Unsent, cx: &mut Context<Self>) {
        if let Unsent::StoppedWaiting { running } = why {
            // Nothing failed and the run did not stop: the statement is
            // still going and the agent gave up waiting.
            self.push_not_sent(still_running(running + 1), cx);
        }
        self.push_not_run_after(after, rest, why, cx);
    }

    /// Both lists are built and merged here, so a row written by `run_file`
    /// and one written by `complete_run` cannot differ in shape, and the
    /// user cannot tell which path wrote which.
    pub(super) fn push_not_run_after(&mut self, after: usize, rest: usize, why: Unsent, cx: &mut Context<Self>) {
        self.push_not_run_from(after + 1, rest, why, cx);
    }

    /// [`Self::push_not_run_after`] for `count` statements from `from`
    /// (0-based) on.
    pub(super) fn push_not_run_from(&mut self, from: usize, count: usize, why: Unsent, cx: &mut Context<Self>) {
        if count == 0 {
            return;
        }
        let texts = self.statement_texts(from, from + count - 1, cx);
        self.push_not_run((from..).zip(texts).collect(), why, cx);
    }

    /// The text of statements `first..=last` (0-based) as the editor holds
    /// them, those that there are.
    pub(super) fn statement_texts(&self, first: usize, last: usize, cx: &gpui_kit::App) -> Vec<String> {
        let text = self.editor.read(cx).value().to_string();
        (first..=last).filter_map(|ix| self.statements.get(ix).and_then(|s| text.get(s.range().clone())).map(str::to_string)).collect()
    }

    /// One "Not run" row for each of `statements` (0-based number, SQL).
    pub(super) fn push_not_run(&mut self, statements: Vec<(usize, String)>, why: Unsent, cx: &mut Context<Self>) {
        if self.is_table_tab() || statements.is_empty() {
            return;
        }
        let rows: Vec<NotSentRow> = statements.iter().map(|(ix, sql)| not_run(ix + 1, sql, why)).collect();
        for mut row in rows {
            self.place_row(&mut row, cx);
            match self.not_sent.iter().position(|r| r.key == row.key) {
                Some(at) => self.not_sent[at] = row,
                None => self.not_sent.push(row),
            }
        }
        // Whoever wrote them, the list reads in the file's order: the two
        // callers interleave, and "Statement 5" above "Statement 3" would
        // reasonably be read as the order they were in.
        self.not_sent.sort_by_key(|r| statement_number(&r.key));
        if self.run_by.is_none() {
            self.front_activity(cx);
            self.log.to_foot();
        }
        cx.notify();
    }
}

/// `error` as a row quotes it, without its own full stop: named by who `by`
/// says is speaking, never by what the words hold. Jnana's own sentences,
/// its SSH tunnel's among them, are no one else's.
fn quoted(error: &str, by: Speaker) -> String {
    let e = error.trim_end_matches('.');
    match by {
        Speaker::Driver => format!("The driver said: {e}"),
        Speaker::Server => format!("The server said: {e}"),
        Speaker::Jnana | Speaker::Ssh => e.to_string(),
    }
}

/// A connect that failed: its words, said to be whose they are (`by`, from
/// where the error was made).
///
/// It is quoted in sans, through the sentence, never through
/// [`ActivityRunRow::server`]. "The driver said" covers the driver, the
/// network and the operating system, which can't be told apart.
pub(crate) fn from_driver(title: &str, by: Speaker, error: &str) -> NotSentRow {
    let sentence = match error.trim() {
        "" => "Nothing was sent.".to_string(),
        e => format!("{}. Nothing was sent.", quoted(e, by)),
    };
    NotSentRow::new("connect", NoteTone::Error, title.to_string(), sentence).act(Act::ReconnectAndRun)
}

/// Something Jnana itself stopped, in Jnana's own words ("Choose a
/// connection first", "Not connected").
pub(crate) fn jnana_problem(title: &str, sentence: Option<&str>) -> NotSentRow {
    let sentence = sentence.map(str::trim).filter(|s| !s.is_empty()).unwrap_or("Nothing was sent.");
    NotSentRow::new("problem", NoteTone::Error, title.to_string(), sentence.to_string())
}

/// The last connect failed and Jnana is opening a session again; the run
/// waits for it. Nothing has been sent, and the last failure's words say
/// why it is trying.
pub(crate) fn reconnecting(by: Speaker, error: &str) -> NotSentRow {
    let sentence = match error.trim() {
        "" => "Nothing has been sent yet.".to_string(),
        e => format!("{}. Nothing has been sent yet.", quoted(e, by)),
    };
    NotSentRow::new("connect", NoteTone::Info, RECONNECTING, sentence)
}

/// The title of [`reconnecting`]'s row, which never outlives the connect.
const RECONNECTING: &str = "Reconnecting…";

/// The session is open again. It carries the connect row's key, so it
/// replaces the failure rather than sitting under it: one row that moved
/// on, never two that disagree.
pub(crate) fn reconnected() -> NotSentRow {
    NotSentRow::new("connect", NoteTone::Info, "Reconnected", "A new session is open. Run again when you are ready.")
}

/// An agent's COMMIT that Confirm commits held back: it was not sent, and
/// the statement itself is under the row so the user sees what is waiting.
pub(crate) fn held_commit(title: &str, sentence: &str, sql: &str) -> NotSentRow {
    NotSentRow::new("held-commit", NoteTone::Warning, title.to_string(), sentence.to_string()).statement(Some(sql.trim().to_string()))
}

/// A SQL*Plus command the run stopped at: why it wasn't sent, with the
/// statement under it.
pub(crate) fn sqlplus(title: &str, help: &str, sql: &str) -> NotSentRow {
    NotSentRow::new("sqlplus", NoteTone::Error, title.to_string(), help.to_string()).statement(Some(sql.to_string()))
}

/// Commit (or Roll back) named a transaction that had already ended, so
/// nothing was sent. It is a not-sent row rather than a transaction row:
/// what did not happen here is the commit, not the transaction's end.
pub(crate) fn commit_gone() -> NotSentRow {
    NotSentRow::new("gone", NoteTone::Warning, "Commit wasn’t sent", "This transaction already ended.")
}

/// Nothing at the cursor to run.
pub(crate) fn nothing_to_run() -> NotSentRow {
    NotSentRow::new("nothing", NoteTone::Info, "Nothing to run", "The editor holds no statement at the cursor.")
}

/// A run the gate refused: its own message as the title, the statement it
/// refused under it, and what was (not) sent.
pub(crate) fn for_refusal(r: &jnana_db::Refusal, note: &str) -> NotSentRow {
    NotSentRow::new("refused", NoteTone::Error, r.message.clone(), note.to_string()).statement(Some(r.statement.trim().to_string()))
}

/// The run stopped at a confirmation the user cancelled: the statement it
/// asked about, and the ones after it, were not run.
pub(crate) fn stopped_at_confirmation(statement: usize, rest: usize) -> NotSentRow {
    let sentence = match rest {
        0 => format!("Its confirmation was cancelled, so the run stopped there: statement {statement} wasn’t run."),
        1 => "Its confirmation was cancelled, so the run stopped there: it and the statement after it weren’t run.".to_string(),
        n => format!("Its confirmation was cancelled, so the run stopped there: it and the {n} statements after it weren’t run."),
    };
    NotSentRow::new("stopped", NoteTone::Warning, format!("Statement {statement} wasn’t run"), sentence).not_run()
}

/// Why the rest of a file run wasn't sent after the file was edited under it.
pub(crate) fn file_changed(title: &str, sentence: &str) -> NotSentRow {
    NotSentRow::new("stopped", NoteTone::Warning, title.to_string(), sentence.to_string()).not_run()
}

/// One row per statement that was waiting its turn when the run stopped:
/// "Not run", with the statement itself, so the user can see exactly what
/// did not happen rather than only a count.
pub(crate) fn not_run(number: usize, sql: &str, why: Unsent) -> NotSentRow {
    NotSentRow::new(format!("not-run-{number}"), NoteTone::Warning, format!("Statement {number}"), why.sentence())
        .statement(Some(sql.trim().to_string()))
        .not_run()
}

/// The summary over those rows: what is still going. Info, not a warning —
/// nothing has gone wrong yet. The wording is the user's, approved in
/// phase 23 (QA 24).
///
/// It says nothing about the rest of the file, and must not. A part goes to
/// the server as one script, so when `wait_ms` runs out mid-part the
/// statements behind this one have *already been sent* and will run. The
/// earlier wording claimed Jnana hadn't sent them, which was false in
/// exactly the case this row exists for. Only the per-statement rows speak
/// about sending, and they are written only for statements genuinely not
/// sent.
pub(crate) fn still_running(number: usize) -> NotSentRow {
    NotSentRow::new("still-running", NoteTone::Info, format!("Statement {number} is still running"), "The agent stopped waiting for it.")
}

/// The statement a "Not run" row is about, for ordering them: one list in
/// the file's order however many callers wrote into it. A row that is about
/// no statement keeps its place above them, where the summary of why the
/// rest never went belongs.
pub(crate) fn statement_number(key: &str) -> (u8, usize) {
    match key.strip_prefix("not-run-").and_then(|n| n.parse().ok()) {
        Some(n) => (1, n),
        None => (0, 0),
    }
}

/// A transaction lost with its session. A **transaction** row, not a
/// not-sent one: "Not sent" beside a lost transaction invites the reading
/// that nothing happened, when its writes were sent and the server has
/// undone them. The words are the message's own
/// ([`crate::messages::for_lost_commit`]), so the two surfaces cannot drift
/// apart while both exist.
pub(crate) fn lost_commit(message: &crate::messages::Message) -> NotSentRow {
    let sentence = message.body.clone().unwrap_or_else(|| "Its writes are undone.".to_string());
    NotSentRow::txn("lost-commit", TxnEnding::RolledBack, message.title.clone(), sentence).act(Act::Reconnect)
}

/// The COMMIT or ROLLBACK itself failed. **Not** a [`from_driver`] row:
/// that one ends "Nothing was sent", and this was sent — it reached the
/// server and came back an error. The transaction is still open and
/// nothing in it is settled, which is what the sentence has to say.
/// One that ended the transaction (`open` false) is said by the error's own
/// words. So is a COMMIT that was sent and never answered (the wait given
/// up, the link gone): the session may not have said yet that its
/// transaction is over, and nothing here may say it is still open.
pub(crate) fn ending_failed(title: &str, error: &str, open: bool) -> NotSentRow {
    if jnana_db::commit_is_unknown(error.trim()) {
        return NotSentRow::new("txn-failed", NoteTone::Warning, "Whether your COMMIT was saved is unknown.", error.trim().to_string());
    }
    let said = match error.trim() {
        "" => String::new(),
        e => format!("The driver said: {e}. "),
    };
    let sentence = if open {
        format!("{said}The transaction is still open: nothing in it is committed or undone.")
    } else {
        error.trim().to_string()
    };
    NotSentRow::new("txn-failed", NoteTone::Error, title.to_string(), sentence)
}

/// A transaction that ended: the user's Commit or Roll back, or one the
/// server ended for them. `held` is what it held, read as it ended — never
/// reconstructed, and `None` writes where the parser could not count them
/// (14n), which the sentence must say rather than print a zero.
pub(crate) fn transaction_ended(ending: TxnEnding, title: &str, held: &crate::txn::TxnHeld) -> NotSentRow {
    // Only an ending that undid something names the agents who wrote in it:
    // `agents_line` says their writes were *not* committed, which on a
    // commit row would be the plain opposite of what happened.
    let agents = match ending {
        TxnEnding::Committed => String::new(),
        // Unknown names them without saying what became of their writes,
        // which is the one thing nobody here knows.
        TxnEnding::Unknown => agents_included(&held.writers),
        TxnEnding::RolledBack | TxnEnding::RolledBackByYou => agents_line(&held.writers),
    };
    let what = match (ending, held.writes) {
        // Committed: nothing was undone, so nothing is listed.
        (TxnEnding::Committed, _) => String::new(),
        // Its COMMIT was on the wire when the session ended, so it may be
        // in the database right now. No count either: a number of writes
        // beside an unknown outcome reads as a number of writes *lost*,
        // which is the claim this row exists not to make.
        //
        // The sentence names the cost of guessing wrong, because "check the
        // data" alone does not stop a user who has already concluded their
        // writes were lost — and that user's next move is to run it again
        // (board q23-transaction-unknown). The wording is the user's,
        // approved in phase 23: the title, this sentence naming the double
        // apply, "Its writes include …", and no action on the row.
        (TxnEnding::Unknown, _) if held.prepared => {
            "Finish it with COMMIT PREPARED or ROLLBACK PREPARED, under the name the statement gave. Don’t run its writes again.".to_string()
        }
        (TxnEnding::Unknown, _) => {
            "It may or may not have committed. Check the data before you run any of it again: if it did commit, running it again applies it twice.".to_string()
        }
        // The size is unknown, and only the size: what happened is certain.
        // No zero stands in for a number Jnana does not have.
        (_, _) if held.unknown => "Whether it held changes isn’t known.".to_string(),
        (_, None) => "Its writes are undone. Jnana couldn’t count them; check the data before you run anything again.".to_string(),
        (_, Some((0, _))) => String::new(),
        (_, Some((1, rows))) => format!("Its write ({}) is undone.", rows_label(rows)),
        (_, Some((n, rows))) => format!("Its {n} writes ({}) are undone.", rows_label(rows)),
    };
    let sentence = [what, agents].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
    NotSentRow::txn("txn", ending, title.to_string(), sentence)
}

fn rows_label(rows: u64) -> String {
    format!("{} row{}", jnana_db::fmt::count(rows), if rows == 1 { "" } else { "s" })
}

/// " Its writes include LedgerBot's." — for a transaction nobody can say
/// the fate of: the agents are named **without** saying what became of
/// their writes, and without counting them. A count here would read as a
/// count of writes lost, which is exactly what is not known.
fn agents_included(writers: &[Option<String>]) -> String {
    match agent_names(writers).as_slice() {
        [] => String::new(),
        [one] => format!(" Its writes include {one}’s."),
        many => format!(" Its writes include those of {}.", many.join(" and ")),
    }
}

/// The agents that wrote in a transaction, each once, in the order they
/// first did. The user's own writes (`None`) name nobody.
fn agent_names(writers: &[Option<String>]) -> Vec<&str> {
    let mut names: Vec<&str> = Vec::new();
    for name in writers.iter().flatten() {
        if !names.contains(&name.as_str()) {
            names.push(name);
        }
    }
    names
}

/// "LedgerBot's writes in it were not committed." — named so nobody thinks
/// an agent's work stuck. Empty when only the user wrote in it.
fn agents_line(writers: &[Option<String>]) -> String {
    match agent_names(writers).as_slice() {
        [] => String::new(),
        [one] => format!("{one}’s writes in it were not committed."),
        // Not "A, B’s writes": the possessive binds to the last name alone,
        // so that reads as if only B's were undone. Naming them after the
        // noun keeps every one of them inside it.
        many => format!("Writes by {} in it were not committed.", many.join(" and ")),
    }
}

/// Every row this module can build, over the awkward combinations: with and
/// without writers, one agent and several, counted and uncounted. Both of
/// phase 23's false sentences only appeared in one combination, so a check
/// that builds each row once would have seen neither.
///
/// A new builder belongs in here. The polarity checks are only as good as
/// this list is complete, and a row left out is exactly the row nobody read
/// back.
#[cfg(test)]
fn every_row() -> Vec<NotSentRow> {
    use crate::txn::TxnHeld;
    let held = |writes, writers: &[&str]| TxnHeld { writes, writers: writers.iter().map(|n| Some(n.to_string())).collect(), inside: false, prepared: false, unknown: false };
    // The real message, not a stub: `lost_commit` borrows its words, so a
    // stub would test the fixture rather than the sentence that ships.
    let txn = jnana_db::TxnId::for_test(7);
    let mut rows = vec![
        from_driver("Couldn’t connect", Speaker::Driver, "connection refused (os error 61)"),
        from_driver("Couldn’t connect", Speaker::Driver, ""),
        jnana_problem("Choose a connection first", Some("Pick one in the sidebar.")),
        jnana_problem("Choose a connection first", None),
        reconnecting(Speaker::Driver, "the session went away"),
        reconnected(),
        held_commit("Its COMMIT waits for you", "Nothing is committed yet.", "COMMIT"),
        commit_gone(),
        sqlplus("SET is a SQL*Plus command, not SQL, so it wasn’t sent.", "A query tab already shows DBMS_OUTPUT.", "set serveroutput on"),
        nothing_to_run(),
        stopped_at_confirmation(3, 4),
        stopped_at_confirmation(3, 0),
        still_running(1),
        for_refusal(
            &jnana_db::Refusal {
                reason: jnana_db::RefuseReason::ReadOnly,
                statement: "delete from orders".into(),
                message: "This connection is read only.".into(),
            },
            crate::messages::NOTHING_SENT,
        ),
        lost_commit(&crate::messages::for_lost_commit(txn, "nfs-prod", true, Some((3, 54)))),
        lost_commit(&crate::messages::for_lost_commit(txn, "nfs-prod", true, None)),
        // A lost ROLLBACK: already undone, which must not read as committed.
        lost_commit(&crate::messages::for_lost_commit(txn, "nfs-prod", false, Some((1, 1)))),
        ending_failed("Couldn’t finish the transaction", "deadlock detected", true),
        ending_failed("Couldn’t finish the transaction", "", true),
    ];
    // Each ending gets the title it is actually shown with: a committed row
    // headed "Rolled back." would make the fixture, not the code, the thing
    // under test.
    let titles = [
        (TxnEnding::Committed, "Committed"),
        (TxnEnding::RolledBackByYou, "Rolled back. Nothing in it was committed."),
        (TxnEnding::RolledBack, "The server rolled back your open transaction."),
        (TxnEnding::Unknown, "The connection dropped while your COMMIT ran."),
    ];
    // Every way a run can stop, so each new sentence meets the polarity
    // rules rather than only the one that happened to be written last.
    for why in [
        Unsent::Failed,
        Unsent::Refused,
        Unsent::Confirmation,
        Unsent::Connect,
        Unsent::Stopped,
        Unsent::StoppedWaiting { running: 1 },
    ] {
        rows.push(not_run(2, "delete from orders", why));
    }
    for (ending, title) in titles {
        for writes in [None, Some((1usize, 1u64)), Some((3usize, 54u64))] {
            for writers in [&[][..], &["LedgerBot"][..], &["LedgerBot", "Auditor"][..]] {
                rows.push(transaction_ended(ending, title, &held(writes, writers)));
            }
        }
    }
    rows
}

#[cfg(test)]
mod polarity {
    use super::*;

    /// A sentence assembled from shared parts reads correctly in the case it
    /// was written for and can be the plain opposite of the truth in another
    /// (phase 23: "Nothing was sent" on a COMMIT that *was* sent; "their
    /// writes were not committed" on a commit). Each row is checked against
    /// what its own kind must never say.
    #[test]
    fn no_row_says_the_opposite_of_what_happened() {
        for row in every_row() {
            let said = format!("{} {}", row.title, row.sentence);
            let what = format!("{:?}: {said}", row.kind);
            match row.kind {
                // It ended and it stuck: nothing in it was undone, and no
                // one's writes in it went missing.
                RowKind::Txn(TxnEnding::Committed) => {
                    for lie in ["undone", "not committed", "rolled back", "Nothing in it", "Not sent", "couldn’t count"] {
                        assert!(!said.contains(lie), "a committed transaction must never say “{lie}” — {what}");
                    }
                }
                // Nobody knows. It may claim neither fate, and above all no
                // count: a number of writes beside an unknown outcome reads
                // as a number of writes lost, which is the claim this row
                // exists not to make. Its one permitted use of "commit" is
                // the pair that says it is unknown.
                RowKind::Txn(TxnEnding::Unknown) => {
                    for lie in ["rolled back", "Rolled back", "undone", "Not sent", "were committed", "was committed"] {
                        assert!(!said.contains(lie), "an unknown outcome claims no fate — “{lie}” in: {what}");
                    }
                    assert!(said.contains("may or may not have committed"), "it says plainly that nobody knows — {what}");
                    assert!(said.contains("applies it twice"), "and what running it again would cost — {what}");
                    assert!(!said.chars().any(|c| c.is_ascii_digit()), "no count stands beside an unknown outcome — {what}");
                }
                // It was undone. Its writes *were* sent, so it is never
                // "Not sent", and nothing in it committed.
                RowKind::Txn(_) => {
                    assert!(!said.contains("Not sent") && !said.contains("Nothing was sent"), "its writes were sent — {what}");
                    // The permitted negations are listed one by one, so a
                    // new way of saying "committed" has to be allowed here
                    // deliberately rather than slipping past a loose rule.
                    let affirmative =
                        said.replace("not committed", "").replace("Not committed", "").replace("Nothing in it was committed", "");
                    assert!(!affirmative.contains("committed"), "nothing in it committed — {what}");
                }
                // Nothing of it reached a server, so it never reports an
                // outcome, and never claims a transaction ended.
                RowKind::NotSent => {
                    for lie in ["rows", "updated", "rolled back", "Committed"] {
                        assert!(!said.contains(lie), "nothing was sent, so no outcome — {what}");
                    }
                }
            }
        }
    }

    /// The one row in this module for something that **was** sent: the
    /// COMMIT or ROLLBACK that reached the server and failed. It must never
    /// borrow the connect failure's "Nothing was sent", which is what it
    /// read before it had a builder of its own.
    #[test]
    fn a_statement_that_was_sent_never_says_nothing_was_sent() {
        for error in ["deadlock detected", ""] {
            let row = ending_failed("Couldn’t finish the transaction", error, true);
            assert!(!row.sentence.contains("Nothing was sent"), "{}", row.sentence);
            assert!(row.sentence.contains("still open"), "and it says what is unsettled: {}", row.sentence);
        }
    }

    /// A COMMIT given up while it ran may have committed: the row never says
    /// the transaction is still open, whatever the session has published.
    #[test]
    fn a_commit_given_up_is_never_said_to_be_still_open() {
        let words = "Outcome unknown. You stopped waiting while COMMIT ran: the transaction may or may not be committed. Check the data before you redo any of it.";
        for open in [true, false] {
            let row = ending_failed("Couldn’t finish the transaction", words, open);
            assert_eq!(row.title.as_ref(), "Whether your COMMIT was saved is unknown.");
            assert!(!row.sentence.contains("still open") && !row.sentence.contains("nothing in it"), "{}", row.sentence);
            assert!(row.sentence.contains("may or may not be committed"), "{}", row.sentence);
        }
    }

    /// The summary row says nothing about what was or was not sent (QA 24).
    /// It is written when `wait_ms` runs out mid-part — and a part reaches
    /// the server as one script, so the statements behind the running one
    /// have already been sent and will run. Any claim about sending is
    /// therefore false in the one case this row exists for. Only the
    /// per-statement rows speak about sending, and only for statements
    /// genuinely not sent.
    #[test]
    fn the_summary_row_makes_no_claim_about_what_was_sent() {
        for number in [1, 7] {
            let row = still_running(number);
            let said = row.sentence.to_lowercase();
            assert!(!said.contains("sent") && !said.contains("send"), "the summary row claims something about sending: {}", row.sentence);
            assert!(!said.contains("rest of the file"), "nor about the rest of the file: {}", row.sentence);
            assert!(!row.not_run, "and it is not a Not run row: nothing of it is a statement that did not run");
            // It still says the two things that are true and known.
            assert!(row.title.contains(&format!("Statement {number}")) && row.title.contains("still running"), "{}", row.title);
            assert_eq!(row.sentence, "The agent stopped waiting for it.");
        }
        // The per-statement rows are the ones that may speak about sending.
        assert!(not_run(2, "select 1", Unsent::StoppedWaiting { running: 1 }).sentence.contains("Not sent"));
    }

    /// Where Jnana does not know a number, no digit stands in for it: a zero
    /// or a "1" would read as a fact it does not have.
    #[test]
    fn an_uncounted_row_carries_no_digit_at_all() {
        use crate::txn::TxnHeld;
        for writers in [&[][..], &["LedgerBot"][..]] {
            let held = TxnHeld { writes: None, writers: writers.iter().map(|n| Some(n.to_string())).collect(), inside: false, prepared: false, unknown: false };
            for ending in [TxnEnding::RolledBackByYou, TxnEnding::RolledBack] {
                let row = transaction_ended(ending, "Rolled back.", &held);
                assert!(!row.sentence.chars().any(|c| c.is_ascii_digit()), "{}", row.sentence);
            }
        }
    }

    /// Every "Not run" row says *why* the run stopped, and says it in the
    /// agent's words. QA 24 found the panel saying "It was waiting its turn
    /// when the run stopped" where the agent said "an earlier statement
    /// failed": not false, but it left the user and the agent holding two
    /// different accounts of one event with no way to tell they matched.
    #[test]
    fn every_not_run_row_says_why_the_run_stopped() {
        let why_of = |why: Unsent| not_run(2, "delete from orders", why).sentence.to_string();
        assert_eq!(why_of(Unsent::Failed), "Not sent: an earlier statement failed, so the run stopped there.");
        assert_eq!(why_of(Unsent::Refused), "Not sent: an earlier statement was refused, so the run stopped there.");
        assert_eq!(why_of(Unsent::Confirmation), "Not sent: the run stopped at a confirmation before its turn.");
        assert_eq!(why_of(Unsent::Connect), "Not sent: Jnana couldn’t connect, so nothing in this run was sent.");
        assert_eq!(why_of(Unsent::Stopped), "Not sent: the run was stopped before its turn.");
        // The user approved this one: it stays exactly as it was.
        assert_eq!(why_of(Unsent::StoppedWaiting { running: 1 }), "Not sent: the agent stopped waiting before its turn.");
        // A connect failure never says the run was *stopped*: nothing
        // stopped it, it never began (QA 24).
        assert!(!why_of(Unsent::Connect).contains("stopped"));
        // Each one says it was not sent, and none of them says it ran.
        for why in [Unsent::Failed, Unsent::Refused, Unsent::Confirmation, Unsent::Connect, Unsent::Stopped, Unsent::StoppedWaiting { running: 1 }] {
            let said = why_of(why);
            assert!(said.starts_with("Not sent:"), "{said}");
            assert!(!said.contains("rows") && !said.contains("updated"), "nothing of it ran: {said}");
        }
    }

    /// No row says both that an outcome is unknown and what that outcome
    /// was. A fate word beside "Outcome unknown" answers, in a word, the
    /// question the row beside it says cannot be answered.
    #[test]
    fn no_row_claims_a_fate_for_something_it_calls_unknown() {
        for row in every_row() {
            let said = format!("{} {}", row.title, row.sentence);
            if !said.contains("unknown") && !said.contains("may or may not") {
                continue;
            }
            // The transaction row for an unknown COMMIT has its own,
            // stricter rule above: it has to use "commit" to say that
            // nobody knows ("may or may not have committed"), so a bare ban
            // on the word would forbid the very sentence we want.
            if row.kind == RowKind::Txn(TxnEnding::Unknown) {
                continue;
            }
            for fate in ["rolled back", "Rolled back", "committed", "Committed", "undone"] {
                assert!(!said.contains(fate), "an unknown outcome names no fate — “{fate}” in: {said}");
            }
        }
    }

    /// Several agents are named so that every one of them is inside the
    /// noun: "A, B's writes" binds the possessive to B alone and reads as
    /// if only B's were undone.
    #[test]
    fn several_agents_are_all_named_as_having_written() {
        assert_eq!(agents_line(&[]), "");
        assert_eq!(agents_line(&[Some("LedgerBot".into())]), "LedgerBot’s writes in it were not committed.");
        // Repeats fold; the user's own writes (None) name nobody.
        let many = [Some("LedgerBot".into()), None, Some("Auditor".into()), Some("LedgerBot".into())];
        assert_eq!(agents_line(&many), "Writes by LedgerBot and Auditor in it were not committed.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_connect_failure_quotes_the_driver_not_the_server() {
        let row = from_driver("Couldn’t connect", Speaker::Driver, "connection refused (os error 61)");
        assert_eq!(row.title, "Couldn’t connect");
        // "The driver said" covers the driver, the network and the operating
        // system, which can't be told apart.
        assert_eq!(row.sentence, "The driver said: connection refused (os error 61). Nothing was sent.");
        assert_eq!(row.act, Some(Act::ReconnectAndRun));
        assert!(!row.not_run, "nothing was sent: Not sent, not Not run");
        // Who speaks is told by the error, never read from its words: a
        // server's own that says "tunnel" or "SSH" is still the server's,
        // and Jnana's and its tunnel's end once, unquoted.
        let row = from_driver("Couldn’t connect", Speaker::Server, "the SSH tunnel user is locked.");
        assert_eq!(row.sentence, "The server said: the SSH tunnel user is locked. Nothing was sent.");
        for by in [Speaker::Jnana, Speaker::Ssh] {
            let row = from_driver("Couldn’t reconnect", by, "The host key of bastion changed: ask whoever runs it.");
            assert_eq!(row.sentence, "The host key of bastion changed: ask whoever runs it. Nothing was sent.");
        }
    }

    /// A transaction that ended is never "Not sent": its ending happened,
    /// and the writes it undid were sent. It counts what it held, and names
    /// the agents whose writes went with it.
    #[test]
    fn a_rolled_back_transaction_counts_what_it_undid() {
        let held = crate::txn::TxnHeld { writes: Some((3, 54)), writers: vec![Some("LedgerBot".into()), None, Some("LedgerBot".into())], inside: false, prepared: false, unknown: false };
        let row = transaction_ended(TxnEnding::RolledBack, "The server rolled back your open transaction.", &held);
        assert_eq!(row.kind, RowKind::Txn(TxnEnding::RolledBack));
        assert_eq!(row.sentence, "Its 3 writes (54 rows) are undone. LedgerBot’s writes in it were not committed.");
        assert!(!row.not_run, "the writes were sent, so none of this is Not run");

        // One write, one row: said in the singular, not "1 writes (1 rows)".
        let one = crate::txn::TxnHeld { writes: Some((1, 1)), writers: Vec::new(), inside: false, prepared: false, unknown: false };
        assert_eq!(transaction_ended(TxnEnding::RolledBackByYou, "Rolled back.", &one).sentence, "Its write (1 row) is undone.");
    }

    /// When the parser could not see the transaction's writes (14n), the
    /// sentence says so. It must never print a zero, which would read as
    /// "nothing was lost" — the one thing Jnana does not know.
    #[test]
    fn an_uncounted_transaction_prints_no_number_at_all() {
        let held = crate::txn::TxnHeld { writes: None, writers: vec![Some("LedgerBot".into())], inside: false, prepared: false, unknown: false };
        let row = transaction_ended(TxnEnding::RolledBack, "The server rolled back your open transaction.", &held);
        assert_eq!(
            row.sentence,
            "Its writes are undone. Jnana couldn’t count them; check the data before you run anything again. LedgerBot’s writes in it were not committed."
        );
        assert!(!row.sentence.contains('0'), "no zero stands in for a number Jnana does not have");
        assert!(row.act.is_none(), "and no button offers a list Jnana knows is short");
    }

    /// A commit undid nothing, so it lists nothing — and, above all, it
    /// never names the agents who wrote in it. `agents_line` says their
    /// writes were *not* committed, which on a commit row is the plain
    /// opposite of what happened.
    #[test]
    fn a_commit_lists_nothing_as_undone_and_never_says_writes_were_not_committed() {
        let held = crate::txn::TxnHeld { writes: Some((3, 54)), writers: vec![Some("LedgerBot".into())], inside: false, prepared: false, unknown: false };
        let row = transaction_ended(TxnEnding::Committed, "Committed", &held);
        assert_eq!(row.sentence, "", "a commit has nothing to say past its title");
        assert!(!row.sentence.contains("not committed"), "and must never say the opposite of what it did");
        // The same writers on a rollback are named, so the emptiness above
        // is the ending's doing and not an empty list.
        let undone = transaction_ended(TxnEnding::RolledBack, "Rolled back.", &held);
        assert!(undone.sentence.contains("LedgerBot’s writes in it were not committed."), "{}", undone.sentence);
    }

    #[test]
    fn a_connect_failure_without_a_reason_still_says_nothing_was_sent() {
        assert_eq!(from_driver("Couldn’t connect", Speaker::Driver, "  ").sentence, "Nothing was sent.");
    }

    /// Jnana's own stop is said in Jnana's words, never attributed to a
    /// driver that was never reached.
    #[test]
    fn jnanas_own_stop_is_not_quoted_as_a_driver() {
        let row = jnana_problem("Choose a connection first", Some("Pick one in the sidebar."));
        assert_eq!(row.sentence, "Pick one in the sidebar.");
        assert!(row.act.is_none(), "nothing to reconnect to");
    }

    #[test]
    fn a_cancelled_confirmation_counts_what_did_not_run() {
        assert!(stopped_at_confirmation(4, 0).sentence.ends_with("statement 4 wasn’t run."));
        assert!(stopped_at_confirmation(4, 1).sentence.ends_with("it and the statement after it weren’t run."));
        assert!(stopped_at_confirmation(4, 3).sentence.ends_with("it and the 3 statements after it weren’t run."));
        assert!(stopped_at_confirmation(4, 3).not_run, "they were waiting their turn: Not run");
    }

    /// A row replaces the one with its key, so a state that moves on stays
    /// one row rather than two that disagree.
    #[test]
    fn rows_of_one_kind_replace_each_other() {
        let mut rows = vec![NotSentRow::new("connect", NoteTone::Error, "Couldn’t connect", "…")];
        let next = NotSentRow::new("connect", NoteTone::Info, "Reconnected", "…");
        match rows.iter().position(|r| r.key == next.key) {
            Some(at) => rows[at] = next,
            None => rows.insert(0, next),
        }
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].title, "Reconnected");
    }
}
