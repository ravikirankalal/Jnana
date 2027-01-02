//! The session side of a query tab:
//!
//! - **Keep-alive.** A run that finds the session lost: the session
//!   reconnects once by itself and publishes it; the window routes that
//!   [`SessionNotice`] here, and it shows as one notice above the editor:
//!   "Reconnected to nfs-prod. Your last statement did not run; run it
//!   again." with Run again and Dismiss. Nothing re-runs on its own.
//! - **Production commits.** After a run on a connection that confirms
//!   commits, its writes are tied to the open transaction that
//!   [`Transactions`] projects from the session's events; the strip under the output bar offers Roll back and
//!   Commit with the auto-rollback countdown, and the gutter marks the
//!   statements waiting. DDL that MySQL and Oracle commit at once is asked
//!   about before it runs.
//! - **Held runs.** A tab restored at launch does not connect by itself: its
//!   table query waits until the window connects the connection.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Context, Entity, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, rems,
};
use jnana_connections::{ConnStatus, ConnectionRegistry, SessionKey, SessionNotice};
use jnana_db::{BlockedBy, Epoch, Gated, InFlight, Lease, Outcome, ReconnectMode, RollbackCause, RunRequest, StatementResult, TxnId, UserSession};
use jnana_ui::AppIcon;
use jnana_ui::system::{Band, CommitBar, MarkKind, Spinner, StateMark, TxnEnding};

use super::{Message, OutputBody, QueryTab, RunKind, Tone};
use crate::esc_stops::EscStops;
use crate::messages;
use crate::txn::{self, RunWrites, TxEvent, Transactions};

/// How long a statement runs before Jnana asks whether it waits for a lock,
/// and how often after that (as the table tab does).
const LOCK_ASK_AFTER: Duration = Duration::from_secs(3);
const LOCK_ASK_EVERY: Duration = Duration::from_secs(5);

/// How often a running statement is looked at for its time limit having
/// passed with the statement left running.
const LIMIT_LOOK_EVERY: Duration = Duration::from_millis(500);

/// The end of a lost session's sentence while a reconnect is on its way.
const RECONNECTING: &str = " Jnana is reconnecting.";

/// A loss before the one the strip names, still said with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Earlier {
    RolledBack(TxnId),
    MaybeCommitted(TxnId),
    /// A statement whose outcome isn't known, in no transaction.
    Statement,
}

impl Earlier {
    /// Beside a later loss that had something of its own.
    fn too(&self) -> String {
        match self {
            Earlier::RolledBack(id) => format!("Transaction {id} was rolled back too."),
            Earlier::MaybeCommitted(id) => format!("Transaction {id} may or may not be committed."),
            Earlier::Statement => "Whether an earlier statement took effect isn’t known.".into(),
        }
    }

    /// Under a later loss that had nothing of its own.
    fn before(&self) -> String {
        match self {
            Earlier::RolledBack(id) => format!("Before that, transaction {id} was rolled back."),
            Earlier::MaybeCommitted(id) => format!("Before that, transaction {id} may or may not have been committed."),
            Earlier::Statement => "Before that, whether a running statement took effect isn’t known.".into(),
        }
    }
}

/// What the strip under the output bar says after a lost session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LostStrip {
    Lost {
        name: String,
        /// "14:32".
        at: String,
        /// The transaction the server rolled back: id, writes, rows.
        txn: Option<(TxnId, usize, u64)>,
        /// The profile reconnects only when the user chooses.
        manual: bool,
        production: bool,
        /// A fresh session replaced it.
        reconnected: bool,
        /// The link dropped while `txn`'s COMMIT ran: it may or may not be
        /// committed (nothing is said to be undone).
        commit_unknown: bool,
        /// A run went out since, on whichever connection took its place:
        /// Jnana is no longer reconnecting for this tab.
        run_since: bool,
    },
    /// Reconnecting failed: the server's words.
    Failed { name: String, message: String },
}

impl LostStrip {
    /// Whether it still waits for a session: nothing has replaced the lost
    /// one, and no run went out since.
    fn waits_for_session(&self) -> bool {
        matches!(self, LostStrip::Lost { reconnected: false, run_since: false, .. } | LostStrip::Failed { .. })
    }
}

impl LostStrip {
    pub fn reconnected(&self) -> bool {
        matches!(self, LostStrip::Lost { reconnected: true, .. })
    }

    /// The strip's bold lead and the rest (approved mockups 3.0a, 3.0d).
    pub fn text(&self) -> (String, String) {
        match self {
            LostStrip::Lost { name, at, txn: Some((id, writes, rows)), manual, reconnected, commit_unknown: true, run_since, .. } => {
                let then = if *run_since {
                    ""
                } else if *reconnected {
                    " Jnana reconnected; nothing has run since."
                } else if *manual {
                    " Reconnect to continue."
                } else {
                    ""
                };
                let with = match writes {
                    0 => String::new(),
                    n => format!(", with its {} ({})", messages::plural(*n as u64, "write"), messages::plural(*rows, "row")),
                };
                (
                    format!("Transaction {id} may or may not be committed."),
                    format!("{name} lost its session at {at} while COMMIT ran{with}. Check the data before you redo any of it.{then}"),
                )
            }
            LostStrip::Lost { name, at, txn: Some((id, writes, rows)), manual, reconnected, run_since, .. } => {
                // With no writes there is nothing to say was undone.
                let undone = match writes {
                    0 => String::new(),
                    n => format!(
                        ", so its {} ({}) {} undone",
                        messages::plural(*n as u64, "write"),
                        messages::plural(*rows, "row"),
                        if *n == 1 { "is" } else { "are" }
                    ),
                };
                let then = if *run_since {
                    ""
                } else if *reconnected {
                    " Jnana reconnected; nothing has run since."
                } else if *manual {
                    " Reconnect to continue."
                } else {
                    " Jnana is reconnecting."
                };
                let when = if *manual && !*reconnected { String::new() } else { format!(" at {at}") };
                (format!("Transaction {id} was rolled back by the server."), format!("{name} lost its session{when}{undone}.{then}"))
            }
            // No transaction Jnana knows of, but a statement was running:
            // it is never said that nothing was undone.
            LostStrip::Lost { name, at, txn: None, commit_unknown: true, manual, reconnected, .. } => {
                let then = match (*reconnected, *manual) {
                    (true, _) => "",
                    (false, true) => " Reconnect to continue.",
                    (false, false) => RECONNECTING,
                };
                (
                    format!("{name} lost its session at {at}."),
                    format!("A statement was still running: whether it took effect isn’t known. Check the data before you run it again.{then}"),
                )
            }
            LostStrip::Lost { name, at, txn: None, manual: true, reconnected: false, production, .. } => {
                let who = if *production { "Production".to_string() } else { name.clone() };
                (
                    format!("{name} lost its session at {at}."),
                    format!("{who} reconnects only when you choose. No transaction was open, so nothing was undone."),
                )
            }
            LostStrip::Lost { name, txn: None, reconnected: true, .. } => {
                (format!("{name} lost its session and reconnected."), "No transaction was open, so nothing was undone.".into())
            }
            LostStrip::Lost { name, txn: None, .. } => {
                (format!("{name} lost its session."), "No transaction was open, so nothing was undone. Jnana is reconnecting.".into())
            }
            LostStrip::Failed { name, message } => {
                // One line: the server's words follow here, not "below".
                let message = message.replace("The server\u{2019}s message is below.", "");
                let message = message.split_whitespace().collect::<Vec<_>>().join(" ");
                let message = message.trim_end_matches('.');
                (format!("Couldn’t reconnect to {name}."), format!("{message}. Your tabs and scripts are kept."))
            }
        }
    }

    /// The strip's tone: info once nothing was undone and Jnana reconnected.
    pub fn is_info(&self) -> bool {
        matches!(self, LostStrip::Lost { txn: None, reconnected: true, commit_unknown: false, .. })
    }

    /// Its button: Reconnect while a Manual session waits, Try again after a
    /// failed reconnect.
    pub fn action(&self) -> Option<&'static str> {
        match self {
            LostStrip::Lost { manual: true, reconnected: false, .. } => Some("Reconnect"),
            LostStrip::Failed { .. } => Some("Try again"),
            _ => None,
        }
    }
}

/// Settings and temporary tables a fresh session did not restore (3.0c).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotRestored {
    pub name: String,
    pub epoch: Epoch,
    pub settings: Vec<String>,
    pub temp: Vec<String>,
    /// "Show 2 more" was clicked.
    pub expanded: bool,
    pub replay: Replay,
}

/// How Replay settings went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Replay {
    Idle,
    Running,
    /// Each setting sent, with its error (refused or failed) if any.
    Done(Vec<(String, Option<String>)>),
    /// The session was lost again before Replay ran: nothing was replayed.
    Stale,
}

/// How many settings the panel lists before "Show n more".
pub const SHOWN_SETTINGS: usize = 4;

impl NotRestored {
    /// "Reconnected to nfs-uat. 6 session settings and 2 temporary tables
    /// weren’t restored."
    pub fn title(&self) -> String {
        let mut parts = Vec::new();
        if !self.settings.is_empty() {
            parts.push(messages::plural(self.settings.len() as u64, "session setting"));
        }
        if !self.temp.is_empty() {
            parts.push(messages::plural(self.temp.len() as u64, "temporary table"));
        }
        let verb = if self.settings.len() + self.temp.len() == 1 { "wasn’t" } else { "weren’t" };
        format!("Reconnected to {}. {} {verb} restored.", self.name, parts.join(" and "))
    }

    /// The panel's title after Replay.
    pub fn replay_title(&self) -> Option<String> {
        let n = self.settings.len();
        match &self.replay {
            Replay::Idle => None,
            Replay::Running => Some(format!("Replaying {} on {}…", messages::plural(n as u64, "setting"), self.name)),
            Replay::Done(results) => {
                let ok = results.iter().filter(|(_, e)| e.is_none()).count();
                Some(if ok == n && results.len() == n {
                    format!("✓ Restored {} on {}.", messages::plural(n as u64, "setting"), self.name)
                } else {
                    format!("{ok} of {n} settings restored on {}.", self.name)
                })
            }
            Replay::Stale => Some("Nothing was replayed.".into()),
        }
    }

    /// The line under the panel.
    pub fn foot(&self) -> Option<String> {
        match &self.replay {
            Replay::Stale => Some(format!(
                "{} lost its session again before Replay ran. Run the settings yourself if you still need them.",
                self.name
            )),
            _ if self.temp.is_empty() => None,
            Replay::Done(_) => Some(format!("Temporary tables {} are still gone.", and_list(&self.temp))),
            _ => Some(format!("Temporary tables are gone and aren’t replayed: {}.", self.temp.join(", "))),
        }
    }
}

/// "a", "a and b", "a, b and c".
fn and_list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// The statement an [`InFlight`] names.
pub(super) fn in_flight_statement(f: &InFlight) -> &str {
    match f {
        InFlight::Unknown { statement } | InFlight::RolledBack { statement, .. } => statement.trim(),
    }
}

/// The user's Reconnect, waiting for the connection to say how it went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AwaitReconnect {
    /// Then send the failed run's statements again.
    pub run_again: bool,
    /// The tab's own wait for a connection of its own: the connection's
    /// status says nothing of it.
    pub own: bool,
    /// Every connection is busy: it stands in the pool's line.
    pub queued: bool,
    /// Then run the grid's kept changes again ("Reconnect and run again").
    pub edits: bool,
}

/// The notice after a lost session was replaced.
pub(super) fn reconnected_text(name: &str) -> String {
    format!("Reconnected to {name}. Your last statement did not run; run it again.")
}

impl QueryTab {
    /// Holds (or releases) this tab's runs until its connection is open: a
    /// held tab never opens the session itself. The window holds the tabs
    /// it restores at launch and releases them when it connects.
    pub fn set_held(&mut self, held: bool, cx: &mut Context<Self>) {
        if self.held != held {
            self.held = held;
            cx.notify();
        }
    }

    /// Whether the tab waits for the window to connect its connection.
    pub fn is_held(&self) -> bool {
        self.held
    }

    /// The keep-alive notice shown above the editor, if any.
    pub fn session_notice(&self) -> Option<&SharedString> {
        self.notice.as_ref()
    }

    /// Says once, above the editor, that the session `name` was replaced
    /// and the last statement did not run.
    pub fn note_reconnected(&mut self, name: &str, cx: &mut Context<Self>) {
        self.notice = Some(reconnected_text(name).into());
        cx.notify();
    }

    /// Shows what the session said happened to it, routed here by the
    /// window (approved mockups 3.0a–d):
    ///
    /// - **Lost.** A strip under the output bar says what went with the
    ///   session (its transaction, rolled back by the server) and what
    ///   Jnana did; a Manual profile waits there for Reconnect. A statement
    ///   that was in flight reads "Rolled back with transaction 7" or
    ///   "Outcome unknown" under its own row in Activity (phase 23): it
    ///   *was* sent, so it keeps its run row and the note goes beneath it.
    /// - **Reconnected.** The strip says so; settings and temporary tables
    ///   the fresh session did not restore show above the editor, with
    ///   Replay settings. A run refused because the session was already
    ///   lost offers Run again.
    /// - **Reconnect failed.** The strip offers Try again.
    pub fn apply_session_notice(&mut self, notice: &SessionNotice, cx: &mut Context<Self>) {
        let Some(id) = self.connection(cx) else { return };
        let during_run = self.running.is_some();
        let (name, manual, production) = ConnectionRegistry::global(cx)
            .read(cx)
            .profile(id)
            .map(|p| (p.display_name(), p.reconnect == ReconnectMode::Manual, p.environment == Some(jnana_db::Environment::Production)))
            .unwrap_or_default();
        match notice {
            SessionNotice::Lost { txn, in_flight, settings, temp_objects, .. } => {
                // Another session of the connection that lost nothing never
                // takes over from a loss still on show: "nothing was undone"
                // would be said over what was. A failed Reconnect stands
                // over the loss it was for.
                let shown = match &self.lost_strip {
                    Some(LostStrip::Failed { .. }) => self.lost_before.as_ref(),
                    shown => shown.as_ref(),
                };
                let told = matches!(
                    shown,
                    Some(LostStrip::Lost { reconnected: false, txn: Some(_), .. } | LostStrip::Lost { reconnected: false, commit_unknown: true, .. })
                );
                // The table's own load cut short took no effect: a read is
                // the one thing in flight that is known to.
                let read = txn.is_none() && matches!(in_flight, Some(InFlight::Unknown { statement }) if self.is_own_load(statement));
                if told && txn.is_none() && (in_flight.is_none() || read) {
                    return;
                }
                self.not_run_asked = false;
                // What the strip held is said beside the new loss, a
                // transaction or a statement alike; only a strip that has
                // gone takes it along.
                match shown {
                    Some(LostStrip::Lost { txn: Some((id, ..)), commit_unknown, .. }) => {
                        if txn.as_ref().is_none_or(|t| t.id != *id) {
                            self.lost_earlier.push(if *commit_unknown { Earlier::MaybeCommitted(*id) } else { Earlier::RolledBack(*id) });
                        }
                    }
                    Some(LostStrip::Lost { txn: None, commit_unknown: true, .. }) => self.lost_earlier.push(Earlier::Statement),
                    Some(_) => {}
                    None => self.lost_earlier.clear(),
                }
                let writes = txn.as_ref().map(|t| (t.statements, t.rows_changed));
                self.lost_in_flight = in_flight.clone();
                self.lost_writes = writes;
                self.lost_temp = temp_objects.clone();
                self.lost_settings = settings.clone();
                self.lost_before = None;
                self.lost_strip = Some(LostStrip::Lost {
                    name: name.clone(),
                    at: chrono::Local::now().format("%H:%M").to_string(),
                    txn: txn.as_ref().map(|t| (t.id, t.statements, t.rows_changed)),
                    manual,
                    production,
                    reconnected: false,
                    // The session reports a COMMIT in flight as unknown.
                    commit_unknown: !read && matches!(in_flight, Some(InFlight::Unknown { .. })),
                    run_since: false,
                });
                self.lost_read = read;
                // The statement in flight, if its run already reported it.
                if let Some(f) = in_flight {
                    self.restate_in_flight(f, false, cx);
                }
            }
            SessionNotice::Reconnected { epoch, not_restored } => {
                if during_run {
                    self.run_notice = Some(true);
                }
                // A run the lost session refused can run again, but only when
                // none of it reached the server (each statement says whether
                // it was sent): Run again resends the whole run.
                let refused_run = self.lost_in_flight.is_none()
                    && self.run_sent == 0
                    && (during_run || self.messages.iter().any(|m| m.session_lost));
                // Reconnected: the lost messages need no Reconnect any more.
                for m in &mut self.messages {
                    m.session_lost = false;
                }
                // A failed reconnect stands over what was lost: that is
                // what the news is about, not the failure any more.
                let was = match self.lost_strip.take() {
                    Some(LostStrip::Failed { .. }) => self.lost_before.take(),
                    was => was,
                };
                match was {
                    // The tab has gone on already: only what was undone is
                    // still news.
                    Some(strip @ LostStrip::Lost { txn: Some(_), run_since: true, .. }) => self.lost_strip = Some(strip),
                    Some(LostStrip::Lost { run_since: true, .. }) => {}
                    Some(LostStrip::Lost { name, at, txn, manual, production, commit_unknown, .. }) => {
                        // With nothing undone, the user's own Reconnect needs no strip.
                        if txn.is_some() || commit_unknown || !manual || !self.lost_earlier.is_empty() {
                            self.lost_strip =
                                Some(LostStrip::Lost { name, at, txn, manual, production, reconnected: true, commit_unknown, run_since: false });
                        }
                    }
                    // No loss of this tab's is on show: what another
                    // session's reconnect lost or kept isn't known here, so
                    // nothing is claimed.
                    _ => {}
                }
                if let Some(f) = self.lost_in_flight.clone() {
                    self.restate_in_flight(&f, true, cx);
                }
                let temp = std::mem::take(&mut self.lost_temp);
                self.not_restored = (!not_restored.is_empty() || !temp.is_empty()).then(|| NotRestored {
                    name: name.clone(),
                    epoch: *epoch,
                    settings: not_restored.clone(),
                    temp,
                    expanded: false,
                    replay: Replay::Idle,
                });
                // A table tab's read is sent again by itself: there is
                // nothing for the user to run again.
                if refused_run && (manual || !self.is_table_tab()) {
                    self.note_reconnected(&name, cx);
                }
            }
            SessionNotice::ReconnectFailed { message, by } => {
                if during_run {
                    self.run_notice = Some(false);
                }
                self.fail_strip(name, message.clone());
                let mut m = Message::new(Tone::Error, "Couldn’t reconnect", Some(message.clone()));
                m.session_lost = true;
                m.offers_run_again = self.run_sent == 0;
                // The tab's own row says it too, in the driver's voice: a
                // reconnect that failed on its own is news the user never
                // asked for, so it must not be only in Messages (phase 23).
                self.push_not_sent(super::not_sent::from_driver("Couldn’t reconnect", *by, message), cx);
                self.messages.push(m);
                self.keep_one_reconnect();
            }
        }
        cx.notify();
    }

    /// The strip says a reconnect failed; what was lost is kept, to be told
    /// again once one works.
    fn fail_strip(&mut self, name: String, message: String) {
        if let Some(was @ LostStrip::Lost { .. }) = self.lost_strip.replace(LostStrip::Failed { name, message }) {
            self.lost_before = Some(was);
        }
    }

    /// Whether the tab's session is gone and nothing has replaced it: the
    /// window says so beside the connection, which may well be connected.
    pub fn session_is_lost(&self) -> bool {
        self.lost_strip.as_ref().is_some_and(LostStrip::waits_for_session)
    }

    /// Whether the session this tab holds is lost. A tab's own Reconnect
    /// asks this, or whether the whole connection is lost: another tab's
    /// lost session is not its to wait for.
    pub(super) fn held_session_lost(&self, cx: &gpui_kit::App) -> bool {
        let registry = ConnectionRegistry::global(cx).read(cx);
        self.own_session_key(cx).and_then(|key| registry.user_session(key)).is_some_and(|s| s.snapshot().link == jnana_db::Link::Lost)
    }

    /// Whether the last Reconnect failed and nothing has worked since.
    pub fn reconnect_failed(&self) -> bool {
        matches!(self.lost_strip, Some(LostStrip::Failed { .. }))
    }

    /// Whether the connection's Manual setting holds runs back: "after a
    /// lost session nothing runs until you choose Reconnect".
    pub fn waits_for_users_reconnect(&self, cx: &gpui_kit::App) -> bool {
        self.session_is_lost()
            && self.connection(cx).is_some_and(|id| ConnectionRegistry::global(cx).read(cx).profile(id).is_some_and(|p| p.reconnect == ReconnectMode::Manual))
    }

    /// Why the tab sends nothing now, for whoever asked it to.
    pub fn refuses_runs(&self, cx: &gpui_kit::App) -> Option<&'static str> {
        if self.awaiting_reconnect.is_some() {
            return Some("the tab is reconnecting after a lost session");
        }
        self.waits_for_users_reconnect(cx).then_some("the tab lost its session and waits for the user's Reconnect")
    }

    /// A run pressed that isn't sent: said on the strip, which covers
    /// nothing and takes no key.
    pub(super) fn say_not_run(&mut self, cx: &mut Context<Self>) {
        // A table tab with no strip says it on a line of its own: a problem
        // in the messages would take its rows' place.
        if self.lost_strip.is_some() || self.is_table_tab() {
            self.not_run_asked = true;
            cx.notify();
        } else {
            self.show_problem("Not run", Some("This tab is reconnecting. Run it again once it has.".into()), cx);
        }
    }

    /// For anything that would send on the tab's behalf while it sends
    /// nothing ([`Self::refuses_runs`]): why, and said on the strip as a
    /// pressed run is. `None`: it may go.
    pub fn hold_send(&mut self, cx: &mut Context<Self>) -> Option<&'static str> {
        let why = self.refuses_runs(cx)?;
        self.say_not_run(cx);
        Some(why)
    }

    /// The window has just started the connection's own Reconnect: a tab
    /// with a lost session goes along, asking the registry for nothing (that
    /// would start it a second time, or ask the window's question again).
    pub fn join_connections_reconnect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.session_is_lost() || self.awaiting_reconnect.is_some() || self.running.is_some() {
            return;
        }
        let Some(id) = self.connection(cx) else { return };
        self.not_run_asked = false;
        let registry = ConnectionRegistry::global(cx).read(cx);
        // A connection with nothing of its own to bring back says nothing
        // more of this tab: it takes its session now. Else its answer is
        // waited for (`on_session_status`).
        let now = registry.status(id) == ConnStatus::Connected
            && !registry.connection_lost(id)
            && !self.held_session_lost(cx)
            && !registry.tunnel_silent(id)
            && registry.worst_link(id) != Some(jnana_db::Link::Reconnecting);
        if now {
            return self.open_own_session(id, false, window, cx);
        }
        self.awaiting_reconnect = Some(AwaitReconnect { run_again: false, own: false, queued: false, edits: false });
        cx.notify();
    }

    /// The grid's "Reconnect and run again": the user's own Reconnect, and
    /// once the tab has its session, its kept changes are run.
    pub(crate) fn reconnect_then_run_edits(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reconnect(false, window, cx);
        if let Some(wait) = self.awaiting_reconnect.as_mut() {
            wait.edits = true;
        }
    }

    /// Something of the tab's went to the server since its session came back:
    /// "nothing has run since" stops being so.
    pub(crate) fn something_ran(&mut self, cx: &mut Context<Self>) {
        if let Some(LostStrip::Lost { reconnected: true, run_since: run_since @ false, .. }) = &mut self.lost_strip {
            *run_since = true;
            cx.notify();
        }
    }

    /// A run that worked says the tab has a session; what was lost stays
    /// named until the strip goes.
    fn session_worked(&mut self) {
        let was = match self.lost_strip.take() {
            Some(LostStrip::Failed { .. }) => self.lost_before.take(),
            was => was,
        };
        self.lost_strip = was.map(|mut strip| {
            if let LostStrip::Lost { reconnected, run_since, .. } = &mut strip {
                (*reconnected, *run_since) = (true, true);
            }
            strip
        });
    }

    /// Reconnect, from the window: this tab's session again, at once.
    pub fn reconnect_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reconnect(false, window, cx);
    }

    /// The pool closes a lost session, so the connection's Reconnect has
    /// nothing of this tab's to replace: the tab takes a connection of its
    /// own now and asks the server whether it answers.
    pub(super) fn open_own_session(&mut self, id: uuid::Uuid, run_again: bool, window: &mut Window, cx: &mut Context<Self>) {
        // With every connection busy it stands in the pool's line: said on
        // the strip, which Esc and its Cancel leave.
        let queued = ConnectionRegistry::global(cx).read(cx).pool(id).is_some_and(|pool| pool.busy() >= usize::from(pool.limit));
        // What was asked of the connection's wait is asked of this one.
        let edits = self.awaiting_reconnect.is_some_and(|wait| wait.edits);
        self.awaiting_reconnect = Some(AwaitReconnect { run_again, own: true, queued, edits });
        cx.notify();
        // A simulated connection has no pool: the test says how it went.
        #[cfg(any(test, feature = "test-support"))]
        if ConnectionRegistry::global(cx).read(cx).is_simulated(id) {
            return;
        }
        let (me, title) = (self.me, self.title());
        let acquire = match ConnectionRegistry::global(cx).update(cx, |c, _| c.acquire(me, id, title)) {
            Ok(acquire) => acquire,
            Err(e) => return self.own_session_failed(id, e.to_string(), jnana_db::Speaker::Jnana, cx),
        };
        self.reconnect_task = Some(cx.spawn_in(window, async move |this, cx| {
            let opened = match acquire.await {
                Ok(lease) => {
                    let session: Arc<UserSession> = (*lease).clone();
                    let asked = session.clone();
                    let answers = jnana_db::runtime().spawn(async move { asked.ping().await.is_some() }).await.unwrap_or(false);
                    let opened = answers.then(|| (session.id, session.snapshot().epoch));
                    drop(lease);
                    opened.ok_or_else(|| ("The server didn’t answer on the new connection.".to_string(), jnana_db::Speaker::Jnana))
                }
                // A server's refusal reads as the server's.
                Err(jnana_db::AcquireError::Open(e, by)) => Err((e, by)),
                Err(e) => Err((e.to_string(), jnana_db::Speaker::Jnana)),
            };
            _ = this.update_in(cx, |this, window, cx| this.own_session_opened(id, opened, window, cx));
        }));
    }

    /// Esc, or the strip's Cancel: the tab's own Reconnect stops waiting and
    /// leaves the pool's line. Nothing changed: the session is still lost.
    /// `false` when there was none.
    pub(super) fn cancel_own_reconnect(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.awaiting_reconnect.is_some_and(|wait| wait.own) {
            return false;
        }
        self.awaiting_reconnect = None;
        self.reconnect_task = None;
        self.not_run_asked = false;
        cx.notify();
        true
    }

    /// Whether a Reconnect of this tab is under way: nothing runs meanwhile.
    pub fn is_reconnecting(&self) -> bool {
        self.awaiting_reconnect.is_some()
    }

    /// How [`Self::open_own_session`] ended.
    fn own_session_opened(&mut self, id: uuid::Uuid, opened: Result<(jnana_db::SessionId, Epoch), (String, jnana_db::Speaker)>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(wait) = self.awaiting_reconnect.filter(|wait| wait.own) else { return };
        if self.connection(cx) != Some(id) {
            return;
        }
        let (session, epoch) = match opened {
            Ok(opened) => opened,
            Err((e, by)) => return self.own_session_failed(id, e, by, cx),
        };
        self.last_session = Some(SessionKey::new(id, session));
        let was = match self.lost_strip.take() {
            Some(LostStrip::Failed { .. }) => self.lost_before.take(),
            was => was,
        };
        if let Some(LostStrip::Lost { name, at, txn, manual, production, commit_unknown, .. }) = was {
            // What the fresh session doesn't have: offered for Replay.
            let (settings, temp) = (std::mem::take(&mut self.lost_settings), std::mem::take(&mut self.lost_temp));
            self.not_restored = (!settings.is_empty() || !temp.is_empty())
                .then(|| NotRestored { name: name.clone(), epoch, settings, temp, expanded: false, replay: Replay::Idle });
            // With nothing undone, the user's own Reconnect needs no strip.
            if txn.is_some() || commit_unknown || !manual || !self.lost_earlier.is_empty() {
                self.lost_strip = Some(LostStrip::Lost { name, at, txn, manual, production, reconnected: true, commit_unknown, run_since: false });
            }
        }
        self.reconnected_by_user(wait, window, cx);
    }

    fn own_session_failed(&mut self, id: uuid::Uuid, message: String, by: jnana_db::Speaker, cx: &mut Context<Self>) {
        self.awaiting_reconnect = None;
        let name = ConnectionRegistry::global(cx).read(cx).profile(id).map(|p| p.display_name()).unwrap_or_default();
        self.fail_strip(name, message.clone());
        let mut said = Message::new(Tone::Error, "Couldn’t reconnect", Some(message.clone()));
        said.session_lost = true;
        self.messages.push(said);
        self.push_not_sent(super::not_sent::from_driver("Couldn’t reconnect", by, &message), cx);
        self.keep_one_reconnect();
        cx.notify();
    }

    /// Headless tests: how the tab's own Reconnect went, on a simulated
    /// connection.
    #[cfg(any(test, feature = "test-support"))]
    pub fn finish_reconnect_for_test(&mut self, outcome: Result<(), String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.connection(cx) else { return };
        let outcome = outcome.map(|_| (jnana_db::SessionId::FIRST, Epoch::FIRST)).map_err(|e| (e, jnana_db::Speaker::Jnana));
        self.own_session_opened(id, outcome, window, cx);
    }

    /// The user's Reconnect brought a session: say so, and send what they
    /// asked to have sent again.
    fn reconnected_by_user(&mut self, wait: AwaitReconnect, window: &mut Window, cx: &mut Context<Self>) {
        self.awaiting_reconnect = None;
        for m in &mut self.messages {
            m.session_lost = false;
        }
        self.messages.push(Message::new(Tone::Success, "Reconnected", None));
        // The same row the failure wrote, moved on rather than a second one
        // that disagrees with it (phase 23).
        self.push_not_sent(super::not_sent::reconnected(), cx);
        if wait.run_again && self.is_table_tab() {
            // A table tab's Retry: load the table query as the bar says now.
            self.start(RunKind::Table, window, cx);
        } else if wait.run_again && let Some(script) = self.last_script.clone() {
            let kind = self.run_kind.unwrap_or(RunKind::Statement);
            self.launch_again(script, kind, window, cx);
        }
        if wait.edits {
            let results = self.results_ui.clone();
            window.defer(cx, move |window, cx| results.update(cx, |c, cx| c.run_edits_again(window, cx)));
        }
        cx.notify();
    }

    /// Whether a lost session was replaced without the user's Reconnect:
    /// not on a Manual profile, nor when the reconnect failed, nor on a
    /// connection that is no longer there (nothing connects one for this).
    pub(super) fn reconnects_itself(&self, cx: &Context<Self>) -> bool {
        let Some(id) = self.connection(cx) else { return false };
        let registry = ConnectionRegistry::global(cx).read(cx);
        let manual = registry.profile(id).is_some_and(|p| p.reconnect == ReconnectMode::Manual);
        let lost = self.own_session_key(cx).and_then(|key| registry.user_session(key)).is_some_and(|s| s.snapshot().link == jnana_db::Link::Lost);
        let live = registry.connection(id).is_some();
        #[cfg(any(test, feature = "test-support"))]
        let live = live || self.simulated.is_some();
        live && !manual && !lost
    }

    /// Why the tab's session ended, when one of its server sessions did.
    pub(super) fn session_end(&self, cx: &Context<Self>) -> Option<jnana_db::SessionEnd> {
        let key = self.own_session_key(cx)?;
        ConnectionRegistry::global(cx).read(cx).user_session(key)?.snapshot().ended
    }

    /// Rewrites the "Outcome unknown" entry of the statement the lost
    /// session had in flight, now that the session said what became of it.
    fn restate_in_flight(&mut self, in_flight: &InFlight, reconnected: bool, cx: &Context<Self>) {
        let cut = jnana_db::commit_cut_by(self.session_end(cx).as_ref());
        let stmt = in_flight_statement(in_flight);
        let writes = self.lost_writes;
        let read = matches!(in_flight, InFlight::Unknown { .. }) && self.is_own_load(stmt);
        if let Some(m) = self
            .messages
            .iter_mut()
            .rev()
            .find(|m| matches!(m.tone, Tone::Unknown | Tone::Muted) && m.sql.as_deref() == Some(stmt))
        {
            let at = m.at;
            *m = match read {
                true => messages::for_read_lost(stmt, cut),
                false => messages::for_unknown(stmt, cut, Some(in_flight), writes, reconnected),
            };
            m.at = at;
        }
    }

    /// Whether `sql` is a table tab's own load, which Jnana wrote and knows
    /// as a read.
    pub(super) fn is_own_load(&self, sql: &str) -> bool {
        fn bare(sql: &str) -> &str {
            sql.trim().trim_end_matches(';').trim_end()
        }
        self.table.as_ref().is_some_and(|t| bare(&t.sql) == bare(sql))
    }

    /// A run goes out on `session`: what the run before left on screen that
    /// stops being so goes, and this one is watched for a lock wait.
    pub(super) fn on_run_sent(&mut self, session: Arc<UserSession>, cx: &mut Context<Self>) {
        self.run_ignored = false;
        self.results_ui.update(cx, |c, _| {
            c.page_stopped = None;
            c.own_cancel = false;
        });
        self.drop_stale_strip();
        self.watch_past_limit(session.clone(), cx);
        self.watch_lock_wait(session, cx);
    }

    /// Says on the running line, and once among the messages, that the time
    /// limit passed and the statement was left running (`jnana_db` decides
    /// that).
    fn watch_past_limit(&mut self, session: Arc<UserSession>, cx: &mut Context<Self>) {
        self.past_limit = None;
        self.limit_watch = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(LIMIT_LOOK_EVERY).await;
                let words = session.waiting_words();
                let running = this.update(cx, |this, cx| {
                    this.say_past_limit(words, cx);
                    this.running.is_some()
                });
                if !matches!(running, Ok(true)) {
                    break;
                }
            }
        }));
    }

    /// `words`: what the session says of the run waiting or running on, or
    /// nothing any more. New words are also kept among the messages.
    pub(super) fn say_past_limit(&mut self, words: Option<Arc<str>>, cx: &mut Context<Self>) {
        if self.running.is_none() || self.past_limit == words {
            return;
        }
        if let Some(words) = &words {
            self.messages.push(Message::new(Tone::Warning, words.to_string(), None));
        }
        self.past_limit = words;
        cx.notify();
    }

    /// "Jnana reconnected; nothing has run since." stops being so with the
    /// next run, and so does a failed reconnect. What may or may not have
    /// committed stays, without the claim; a strip waiting for Reconnect
    /// stays too. On a Manual profile what was lost stays until dismissed.
    fn drop_stale_strip(&mut self) {
        // The run is on a session: a failed reconnect's news gives way to
        // what it had lost.
        if matches!(self.lost_strip, Some(LostStrip::Failed { .. })) {
            self.lost_strip = self.lost_before.take();
            return;
        }
        let lost_something = !self.lost_earlier.is_empty()
            || matches!(self.lost_strip, Some(LostStrip::Lost { txn: Some(_), .. } | LostStrip::Lost { commit_unknown: true, .. }));
        if let Some(LostStrip::Lost { manual: true, reconnected: true, run_since, .. }) = &mut self.lost_strip
            && lost_something
        {
            *run_since = true;
        } else if let Some(LostStrip::Lost { txn: Some(_), commit_unknown: true, reconnected, manual, run_since, .. }) = &mut self.lost_strip {
            if *reconnected {
                *reconnected = false;
                *manual = false;
                *run_since = true;
            }
        } else if let Some(LostStrip::Lost { txn: Some(_), reconnected: false, manual: false, run_since: run_since @ false, .. }) = &mut self.lost_strip {
            // Sent on another connection, with no word of a reconnect: what
            // was undone stays until the run after this one.
            *run_since = true;
        } else if matches!(self.lost_strip, Some(LostStrip::Lost { manual: false, .. })) {
            self.lost_strip = None;
        } else if matches!(self.lost_strip, Some(LostStrip::Lost { reconnected: true, .. })) {
            self.lost_strip = None;
        }
    }

    /// Asks the server now and then, on the control lane, whether the
    /// running statement waits for another session's lock (the table tab's
    /// detection): only its yes is said.
    fn watch_lock_wait(&mut self, session: Arc<UserSession>, cx: &mut Context<Self>) {
        self.lock_wait = false;
        self.lock_watch = None;
        let Some(connection) = self.connection(cx).and_then(|id| ConnectionRegistry::global(cx).read(cx).connection(id)) else { return };
        self.lock_watch = Some(cx.spawn(async move |this, cx| {
            let mut wait = LOCK_ASK_AFTER;
            loop {
                cx.background_executor().timer(wait).await;
                if !matches!(this.read_with(cx, |this, _| this.running.is_some()), Ok(true)) {
                    break;
                }
                let (connection, session) = (connection.clone(), session.clone());
                let asked = jnana_ui::on_tokio(cx, async move { connection.blocked_by(&session).await }).await;
                let waits = matches!(asked, BlockedBy::Ids(ids) if !ids.is_empty());
                let said = this.update(cx, |this, cx| {
                    this.lock_wait = waits;
                    cx.notify();
                });
                if said.is_err() {
                    break;
                }
                wait = LOCK_ASK_EVERY;
            }
        }));
    }

    /// Dismisses the lost strip.
    pub fn dismiss_lost_strip(&mut self, cx: &mut Context<Self>) {
        if self.lost_strip.take().is_some() {
            cx.notify();
        }
    }

    /// The lost strip shown under the output bar, if any.
    pub fn lost_strip(&self) -> Option<&LostStrip> {
        self.lost_strip.as_ref()
    }

    /// The not-restored panel above the editor, if any.
    pub fn not_restored(&self) -> Option<&NotRestored> {
        self.not_restored.as_ref()
    }

    /// Dismiss on the not-restored panel: the session forgets them too.
    pub fn dismiss_not_restored(&mut self, cx: &mut Context<Self>) {
        let Some(panel) = self.not_restored.take() else { return };
        if let Some(key) = self.own_session_key(cx)
            && let Some(session) = ConnectionRegistry::global(cx).read(cx).user_session(key)
        {
            session.dismiss_not_restored(panel.epoch);
        }
        cx.notify();
    }

    /// Replay settings: runs the settings on the new session, in order,
    /// through the gate; a refused setting does not stop the rest.
    pub fn replay_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = self.not_restored.as_mut() else { return };
        if matches!(panel.replay, Replay::Running) {
            return;
        }
        let epoch = panel.epoch;
        // The settings belong to the connection the tab's last run went to:
        // borrowed again (it is free, else held by this tab).
        let key = self.own_session_key(cx);
        let Some(lease) = self.lease_for_replay(key, epoch, cx) else { return };
        // Your press: never tagged with an agent's step here.
        let req = RunRequest { who: jnana_db::Who::You, ..self.run_request(cx) };
        self.start_replay(lease, epoch, req, window, cx);
    }

    /// The connection whose settings are to be replayed (the session `epoch`
    /// of `key`), borrowed; else says why it can't be.
    fn lease_for_replay(&mut self, key: Option<SessionKey>, epoch: Epoch, cx: &mut Context<Self>) -> Option<Lease> {
        // A lost connection nobody held is closed by the pool: what is open
        // under its number now, if anything, is another session.
        let there = key.filter(|k| {
            ConnectionRegistry::global(cx).read(cx).user_session(*k).is_some_and(|s| s.snapshot().epoch == epoch)
        });
        let Some(key) = there else {
            self.show_problem("The connection was closed", Some("Its settings weren’t replayed. Run them again to set them.".into()), cx);
            return None;
        };
        let (me, title) = (self.me, self.title());
        let lease = ConnectionRegistry::global(cx).update(cx, |c, _| c.try_acquire(me, key.connection, title));
        let (head, body) = match lease {
            Some(lease) if lease.id == key.session => return Some(lease),
            Some(_) => ("That connection is in use", "Replay the settings once its run ends."),
            None => ("Every connection is busy", "Replay the settings once a run ends."),
        };
        self.show_problem(head, Some(body.into()), cx);
        None
    }

    /// Replays the settings on the connection `lease` holds, keeping it
    /// busy until the replay ends.
    fn start_replay(&mut self, lease: Lease, epoch: Epoch, req: RunRequest, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = self.not_restored.as_mut() else { return };
        panel.replay = Replay::Running;
        let (expect_epoch, expect_txn) = (req.expect_epoch, req.expect_txn);
        let key = self.connection(cx).map(|id| SessionKey::new(id, lease.id));
        let work = jnana_ui::on_tokio(cx, async move {
            let gated = lease.replay_settings(epoch, req).await;
            drop(lease);
            gated
        });
        cx.spawn_in(window, async move |this, cx| {
            let gated = work.await;
            _ = this.update_in(cx, |this, window, cx| match gated {
                Gated::NeedsConfirmation(confirmation) => {
                    if let Some(panel) = this.not_restored.as_mut() {
                        panel.replay = Replay::Idle;
                    }
                    let tab = cx.entity().downgrade();
                    this.ask_confirmation(confirmation, window, cx, |_, _| {}, move |token, window, cx| {
                        _ = tab.update(cx, |tab, cx| {
                            let Some(lease) = tab.lease_for_replay(key, epoch, cx) else { return };
                            let req = RunRequest { token: Some(token), expect_epoch, expect_txn, who: jnana_db::Who::You, ..tab.source_request() };
                            tab.start_replay(lease, epoch, req, window, cx);
                        });
                    });
                    cx.notify();
                }
                gated => this.apply_replay(gated, cx),
            });
        })
        .detach();
        cx.notify();
    }

    /// Shows how Replay went: every setting restored, some refused or
    /// failed (each with its reason), or none, the session having been lost
    /// again first.
    pub fn apply_replay(&mut self, gated: Gated<Vec<StatementResult>>, cx: &mut Context<Self>) {
        let Some(panel) = self.not_restored.as_mut() else { return };
        panel.replay = match gated {
            Gated::Ran(results) => Replay::Done(
                results
                    .into_iter()
                    .map(|r| {
                        let err = match r.outcome {
                            Outcome::Error(e) | Outcome::Unknown(e) => Some(jnana_db::error::without_position(&e).into_owned()),
                            _ => None,
                        };
                        (r.sql, err)
                    })
                    .collect(),
            ),
            Gated::Refused(_) => Replay::Stale,
            Gated::NeedsConfirmation(_) => Replay::Idle,
        };
        cx.notify();
    }

    /// "Show 2 more" on the not-restored panel.
    pub fn expand_not_restored(&mut self, cx: &mut Context<Self>) {
        if let Some(panel) = self.not_restored.as_mut() {
            panel.expanded = true;
            cx.notify();
        }
    }

    /// Only the newest lost message offers Reconnect.
    pub(super) fn keep_one_reconnect(&mut self) {
        let Some(last) = self.messages.iter().rposition(|m| m.session_lost) else { return };
        for m in &mut self.messages[..last] {
            m.session_lost = false;
        }
    }

    pub fn dismiss_session_notice(&mut self, cx: &mut Context<Self>) {
        if self.notice.take().is_some() {
            cx.notify();
        }
    }

    /// Run again: sends the statements of the run the lost session refused.
    pub fn run_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Never replaces a run that is going (or waiting for the reconnect).
        if self.running.is_some() || self.awaiting_reconnect.is_some() {
            return;
        }
        self.notice = None;
        let kind = self.run_kind.unwrap_or(RunKind::Statement);
        match kind {
            // The file statements may have moved since; run what ran, as sent.
            RunKind::Script | RunKind::Statement | RunKind::Numbered(_) | RunKind::Range(..) => {
                let Some(script) = self.last_script.clone() else { return };
                self.launch_again(script, kind, window, cx);
            }
            RunKind::Table => self.start(RunKind::Table, window, cx),
        }
        cx.notify();
    }

    /// Whether a run should wait instead of opening the session: the tab is
    /// held. A held tab keeps its table query pending (it runs once the
    /// window connects) but refuses the user's own SQL with a word.
    pub(super) fn hold_run(&mut self, kind: RunKind, id: uuid::Uuid, cx: &mut Context<Self>) -> bool {
        if !self.held {
            return false;
        }
        if kind == RunKind::Table {
            self.pending = Some(kind);
        } else {
            // Nothing starts: an agent's reason goes with it.
            self.next_run_reason = None;
            let name = ConnectionRegistry::global(cx).read(cx).profile(id).map(|p| p.display_name()).unwrap_or_default();
            self.show_problem(&format!("{name} isn’t connected"), Some("Connect it first: click its tab, or Connect in the window.".into()), cx);
        }
        cx.notify();
        true
    }

    /// After a run: its lost message follows what the session said about
    /// its recovery (the notice may come before or after the run ends),
    /// and on a connection that confirms commits its writes are tied to the
    /// open transaction, for the gutter marks and the strip.
    pub(super) fn after_run(&mut self, cx: &mut Context<Self>) {
        let server_answered = std::mem::take(&mut self.server_answered);
        if self.connection(cx).is_none() {
            return;
        }
        // A run that worked, or one the server answered with an error, is
        // proof of a session: nothing says it is lost or asks for a
        // Reconnect any more.
        let worked = !self.messages.iter().any(|m| m.session_lost)
            && (server_answered || self.outputs.iter().any(|o| !matches!(o.body, OutputBody::Error | OutputBody::Pending)));
        if worked && self.session_is_lost() {
            self.session_worked();
        }
        match self.run_notice.take() {
            Some(true) => {
                for m in &mut self.messages {
                    m.session_lost = false;
                }
            }
            Some(false) => self.keep_one_reconnect(),
            None => {}
        }
        // On every connection (Oracle opens a transaction with any DML, a
        // BEGIN does elsewhere): the Commit bar shows its writes and who
        // made them, so the user can always end it.
        let mut run = RunWrites { tab: Some(cx.entity_id()), by: self.run_by.clone(), ..Default::default() };
        // Only this part's statements: a file run that asks records each part
        // as it ends.
        for output in self.outputs.iter().skip(self.stmt_offset) {
            // The session's own classification, reported with the run.
            if !output.kind.is_some_and(|k| k.is_change()) {
                continue;
            }
            if matches!(output.body, OutputBody::Error | OutputBody::Pending) {
                continue;
            }
            run.statements.push(output.sql.clone());
            run.marks.extend(output.statement);
        }
        let Some(key) = self.own_session_key(cx) else { return };
        // Jnana never commits for anyone: the user's commits follow the
        // Autocommit tick (Production always confirms), an agent commits
        // its own.
        Transactions::ensure(cx).update(cx, |t, cx| t.record(key, run, cx));
    }

    /// Whether `agent`'s own COMMIT is held on connection `id`. An agent
    /// never asks to commit: the user allowed each of its writes, and that
    /// covers committing them. `None` when the connection doesn't confirm
    /// commits (it runs as it is); `Some(false)` when no transaction of
    /// anyone else's is open (it runs, and the transaction's row says the
    /// agent committed); `Some(true)` when one is
    /// ([`Self::users_txn_open`]): it waits for the user's Commit.
    pub(super) fn agent_commit_held(&self, id: uuid::Uuid, cx: &Context<Self>) -> Option<bool> {
        let profile = ConnectionRegistry::global(cx).read(cx).profile(id).cloned()?;
        if !txn::confirms_commits(&profile) {
            return None;
        }
        Some(self.users_txn_open(cx))
    }

    /// Whether the transaction open in this tab's session is not an agent's
    /// own: you ran something in it, or no run of an agent's opened it and
    /// none of its writes are recorded. An agent runs nothing here
    /// then.
    pub fn users_txn_open(&self, cx: &App) -> bool {
        let Some(key) = self.own_session_key(cx) else { return false };
        let writers = Transactions::try_global(cx).and_then(|t| t.read(cx).pending(key).map(|p| p.writers().to_vec()));
        let open = writers.is_some() || ConnectionRegistry::global(cx).read(cx).txn(key).is_some();
        let writers = writers.unwrap_or_default();
        let agents = !self.users_ran && writers.iter().all(Option::is_some) && (self.agents_txn || !writers.is_empty());
        // One the session says is the person's, whatever run it was first
        // seen at (found open on the server, MySQL).
        let persons = || ConnectionRegistry::global(cx).read(cx).user_session(key).is_some_and(|s| s.persons_change_open());
        open && (!agents || persons())
    }

    /// Whether an agent's run of statements `first..=last` (1-based) here
    /// would send into your transaction. A COMMIT alone is held for you
    /// instead ([`Self::held_commit`]).
    pub fn agent_kept_out(&self, first: usize, last: usize, cx: &App) -> bool {
        let text = self.editor.read(cx).value();
        let commits = self.engine(cx).is_some_and(|engine| {
            (first..=last).all(|n| self.statements.get(n.wrapping_sub(1)).and_then(|s| text.get(s.range().clone())).is_some_and(|s| jnana_db::AllowKind::is_commit(s, engine)))
        });
        !commits && self.users_txn_open(cx)
    }

    /// Whether the transaction open here was an agent's own until you ran
    /// something in it.
    pub fn users_ran_in_agents_txn(&self) -> bool {
        self.users_ran && self.agents_txn
    }

    /// A run is starting (`run_by` says whose): notes whose the transaction
    /// open now, or opened by it, is. Anything you run in it makes it yours.
    pub(super) fn note_run_for_txn(&mut self, cx: &App) {
        let agent = self.run_by.is_some();
        let key = self.own_session_key(cx);
        let open = key.is_some_and(|key| {
            ConnectionRegistry::global(cx).read(cx).txn(key).is_some()
                || Transactions::try_global(cx).is_some_and(|t| t.read(cx).pending(key).is_some())
        });
        if !open {
            (self.agents_txn, self.users_ran) = (agent, false);
        } else if !agent {
            self.users_ran = true;
        }
    }

    /// Messages says (once) that the agent's COMMIT was held back.
    pub(super) fn tell_held_commit(&mut self, cx: &mut Context<Self>) {
        let Some(held) = self.held_commit.as_mut().filter(|h| !h.told) else { return };
        held.told = true;
        let (sql, rest) = (held.sql.clone(), held.rest);
        let agent = self.run_by.clone().unwrap_or_else(|| "The agent".to_string());
        let connection = self
            .connection(cx)
            .and_then(|id| ConnectionRegistry::global(cx).read(cx).profile(id).map(|p| p.display_name()))
            .unwrap_or_default();
        let (title, body) = crate::allow::held_commit_line(&agent, &sql, &connection, rest);
        // The agent's COMMIT was held back, so it was never sent: its own
        // row says so, with the statement under it (phase 23).
        self.push_not_sent(super::not_sent::held_commit(&title, &body, &sql), cx);
        self.messages.push(Message::new(Tone::Info, title, Some(body)));
    }

    /// The connection's status changed: the user's Reconnect ended, or not yet.
    pub(super) fn on_session_status(&mut self, id: uuid::Uuid, window: &mut Window, cx: &mut Context<Self>) {
        // The tab's own wait answers for itself: an earlier failed
        // Reconnect of the connection says nothing of it.
        let Some(wait) = self.awaiting_reconnect.filter(|wait| !wait.own) else { return };
        if self.connection(cx) != Some(id) {
            return;
        }
        let connections = ConnectionRegistry::global(cx).read(cx);
        // Its own session, or the whole connection: another tab's lost
        // session, and a Reconnect that failed on it, are not this tab's.
        let mine = connections.connection_lost(id) || self.held_session_lost(cx);
        // A Reconnect that failed while other sessions live on leaves the
        // status as it was: its reason ends the wait.
        let (status, by) = match connections.reconnect_error(id).filter(|_| mine) {
            Some((e, by)) => (ConnStatus::Failed(e.to_string()), by),
            None => (connections.status(id), connections.failed_by(id)),
        };
        match status {
            ConnStatus::Connected if !mine => {
                // The connection being fine says nothing of this tab's
                // session, which its Reconnect may have had nothing to
                // replace: it takes one of its own before it says so.
                if self.session_is_lost() {
                    self.open_own_session(id, wait.run_again, window, cx);
                } else {
                    self.reconnected_by_user(wait, window, cx);
                }
            }
            ConnStatus::Failed(e) => {
                self.awaiting_reconnect = None;
                let mut message = Message::new(Tone::Error, "Couldn’t reconnect", Some(e.clone()));
                // The message's own Reconnect buttons stay for a manual retry.
                message.session_lost = true;
                self.messages.push(message);
                self.push_not_sent(super::not_sent::from_driver("Couldn’t reconnect", by, &e), cx);
                self.keep_one_reconnect();
                cx.notify();
            }
            // Connecting was given up: the wait ends, and the strip's
            // Reconnect answers again.
            ConnStatus::Idle => {
                self.awaiting_reconnect = None;
                cx.notify();
            }
            _ => {}
        }
    }

    pub(super) fn on_tx_event(&mut self, event: &TxEvent, cx: &mut Context<Self>) {
        // A table tab's grid hears how its own transaction ended.
        if self.is_table_tab() {
            self.results_ui.update(cx, |c, cx| c.edit_txn_event(event, cx));
        }
        let marks = self.pending_commit_marks(cx);
        if marks != self.pending_marks {
            self.pending_marks = marks;
            cx.notify();
        }
        let own = self.own_session_key(cx);
        let mine = |key: &SessionKey| own == Some(*key);
        // Outcomes go to the tab whose writes they were, else to every tab
        // of the connection.
        let me = cx.entity_id();
        let for_me = |tab: &Option<gpui_kit::EntityId>| tab.is_none_or(|t| t == me);
        match event {
            TxEvent::Changed(id) if mine(id) => {
                // Who wrote it, while it is open (a rollback names them).
                if let Some(p) = Transactions::try_global(cx).and_then(|t| t.read(cx).uncommitted(*id).map(|p| p.writers().to_vec())) {
                    self.txn_writers = p;
                }
                cx.notify();
            }
            TxEvent::Committed { connection, txn, tab } if mine(connection) && for_me(tab) => {
                // Its writes stuck, so its rows need no mark; the panel is
                // told anyway, so the state is one thing and not two.
                self.mark_txn_ended(*txn, TxnEnding::Committed, cx);
                let writers = std::mem::take(&mut self.txn_writers);
                self.commit_waiter = None;
                let line = match self.commit_allowed_for.take() {
                    // The agent's own COMMIT (its allowed writes carry it).
                    Some(agent) => crate::allow::agent_committed_line(&agent),
                    None => "Committed".to_string(),
                };
                // The transaction's own row: committed, so nothing is
                // listed as undone (phase 23). It does not open the panel —
                // a commit is what the user asked for, not news that
                // interrupts them.
                let held = crate::txn::TxnHeld { writes: None, writers, inside: false, prepared: false, unknown: false };
                let row = super::not_sent::transaction_ended(TxnEnding::Committed, &line, &held);
                self.add_not_sent(row, false, cx);
                self.messages.push(Message::new(Tone::Success, line, None));
                cx.notify();
            }
            TxEvent::RolledBack { connection, txn, cause, tab, held } if mine(connection) && for_me(tab) => {
                self.commit_waiter = None;
                let writers = std::mem::take(&mut self.txn_writers);
                let title = match cause {
                    RollbackCause::Timeout => "Rolled back: left open too long. Nothing was committed.",
                    RollbackCause::Server | RollbackCause::SessionLost => "The open transaction was rolled back by the server.",
                    RollbackCause::User | RollbackCause::Failed | RollbackCause::Agent => "Rolled back. Nothing was committed.",
                };
                // Rolled back by itself (not the user's Roll back): an
                // agent's writes in it are named, so nobody thinks they stuck.
                let body = (*cause != RollbackCause::User).then(|| agents_rolled_back(&writers)).flatten();
                self.messages.push(Message::new(Tone::Info, title, body));
                // The transaction's own row, which is not a "not sent" one:
                // its end is the one thing that certainly happened, and the
                // writes it undid were sent (phase 23).
                let ending = if *cause == RollbackCause::User { TxnEnding::RolledBackByYou } else { TxnEnding::RolledBack };
                // Every row of this tab's panel that ran inside it is marked
                // "· rolled back": matched by (connection, txn), never by
                // SQL text or by time (phase 23).
                self.mark_txn_ended(*txn, ending, cx);
                let mut row_held = held.clone();
                // The writers the tab saw, when the event carried none.
                if row_held.writers.is_empty() {
                    row_held.writers = writers.clone();
                }
                self.push_not_sent(super::not_sent::transaction_ended(ending, title, &row_held), cx);
                // Anything the grid read inside it never became true, so the
                // bottom line says so while those rows are on screen — the
                // user's own Roll back included (phase 23).
                self.rows_rolled_back = self.shows_rows();
                if *cause != RollbackCause::User {
                    // A rollback the user didn't make: Activity comes
                    // forward on it (never off the tab they are on for an
                    // agent's run). Their own Roll back, and a commit, do not
                    // interrupt them. A table tab never moves: its band over
                    // the grid says it, with the values kept.
                    if self.run_by.is_none() && !self.is_table_tab() {
                        self.front_activity(cx);
                    }
                }
                cx.notify();
            }
            TxEvent::CommitNote { connection, note } if mine(connection) => {
                self.messages.push(Message::new(Tone::Info, note.clone(), None));
                self.front_activity(cx);
                cx.notify();
            }
            TxEvent::Gone(id) if mine(id) => {
                self.messages.push(Message::new(Tone::Info, jnana_db::TxnError::Gone.to_string(), None));
                // The commit itself was never sent (phase 23).
                self.push_not_sent(super::not_sent::commit_gone(), cx);
                cx.notify();
            }
            TxEvent::Lost { connection, txn, commit, writes, tab } if mine(connection) && for_me(tab) => {
                let name = ConnectionRegistry::global(cx).read(cx).profile(connection.connection).map(|p| p.display_name()).unwrap_or_default();
                let message = messages::for_lost_commit(*txn, &name, *commit, *writes);
                // The commit never reached the server: the tab's own row
                // says so, and it never enters the statement log (phase 23).
                self.push_not_sent(super::not_sent::lost_commit(&message), cx);
                self.messages.push(message);
                cx.notify();
            }
            TxEvent::OutcomeUnknown { connection, txn, tab, held } if mine(connection) && for_me(tab) => {
                self.commit_waiter = None;
                let mut held = held.clone();
                if held.writers.is_empty() {
                    held.writers = std::mem::take(&mut self.txn_writers);
                }
                // Its writes carry "· outcome unknown" rather than nothing:
                // beside rows on other transactions that do carry an ending,
                // a bare "41 updated" would read as committed
                // (q23-transaction-unknown).
                self.mark_txn_ended(*txn, TxnEnding::Unknown, cx);
                // A dropped connection, or a COMMIT the server failed without
                // saying what became of it.
                let title = match (held.prepared, held.inside) {
                    (true, _) => "Your changes are prepared: neither committed nor rolled back.",
                    (_, true) => "Whether your changes were committed is unknown: a statement ended the transaction itself.",
                    _ => "Whether your COMMIT was saved is unknown.",
                };
                self.push_not_sent(super::not_sent::transaction_ended(TxnEnding::Unknown, title, &held), cx);
                // Rows read inside it may be true and may not: the bottom
                // line says exactly that while they are on screen.
                self.rows_commit_unknown = self.shows_rows();
                // News the user never asked for, so Activity comes forward,
                // as it does on a rollback they didn't make; a table tab's
                // band says it over the grid.
                if self.run_by.is_none() && !self.is_table_tab() {
                    self.front_activity(cx);
                }
                let next = match held.prepared {
                    true => "Finish it with COMMIT PREPARED or ROLLBACK PREPARED, under the name the statement gave. Don't run its writes again.",
                    false => "It may or may not have committed. Check the data before you run any of it again: if it did commit, running it again applies it twice.",
                };
                self.messages.push(Message::new(Tone::Unknown, title, Some(next.into())));
                cx.notify();
            }
            TxEvent::Failed { connection, message } if mine(connection) => {
                // The COMMIT or ROLLBACK itself failed: the transaction is
                // still open and nothing is settled, which is the one thing
                // the user must not miss (phase 23).
                // Still open unless the server ended it with its answer.
                let open = ConnectionRegistry::global(cx).read(cx).user_session(*connection).is_none_or(|s| s.snapshot().txn.is_some());
                self.push_not_sent(super::not_sent::ending_failed("Couldn’t finish the transaction", message, open), cx);
                let (tone, title) = if jnana_db::commit_is_unknown(message.trim()) {
                    (Tone::Unknown, "Whether your COMMIT was saved is unknown.")
                } else {
                    (Tone::Error, "Couldn’t finish the transaction")
                };
                self.messages.push(Message::new(tone, title, Some(message.clone())));
                cx.notify();
            }
            _ => {}
        }
    }

    /// The statements (0-based) this tab's gutter marks as waiting for Commit.
    pub fn pending_commit_marks(&self, cx: &Context<Self>) -> Vec<usize> {
        let Some(id) = self.own_session_key(cx) else { return Vec::new() };
        let Some(transactions) = Transactions::try_global(cx) else { return Vec::new() };
        match transactions.read(cx).uncommitted(id) {
            Some(p) if p.tab() == Some(cx.entity_id()) => p.marks().to_vec(),
            _ => Vec::new(),
        }
    }

    /// The Production strip under the output bar: "Not committed yet: only
    /// you can see this. UPDATE changed 42 rows in nfs-prod (Production)."
    /// with Roll back, Commit and "Undone in 4:32 unless you commit".
    pub(super) fn render_commit_strip(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let id = self.own_session_key(cx)?;
        let transactions: Entity<Transactions> = Transactions::try_global(cx)?;
        let (txn_id, summary, remaining, limit, busy, empty, aborted) = {
            let t = transactions.read(cx);
            // Any open transaction, writes or not, Confirm commits on or
            // off: the user can always end what an agent (or they) left
            // open. One with no writes yet waits for a run of this tab to
            // end (a read's own guard transaction comes and goes).
            let pending = t.open(id)?;
            // The grid's edit strip is the bar for a transaction it opened.
            if self.results_ui.read(cx).edits_own_txn(id, pending.id()) {
                return None;
            }
            let empty = !pending.has_writes();
            if empty && self.running.is_some() {
                return None;
            }
            let aborted = pending.aborted();
            let connections = ConnectionRegistry::global(cx).read(cx);
            let profile = connections.profile(id.connection)?;
            let label = txn::connection_label(profile);
            // No Always allow (board AC): the user's commits follow the
            // Autocommit tick; an agent's follow its allowed writes.
            let summary = if empty || aborted { pending.empty_summary(&label) } else { pending.summary(&label) };
            (pending.id(), summary, pending.remaining(Instant::now()), profile.auto_rollback, t.is_busy(id), empty, aborted)
        };
        // Also while the grid, the editor or another tab ends it.
        let busy = busy || txn::commit_under_way(id, cx) || self.results_ui.read(cx).is_ending_edits();
        // "Not committed yet: …" heads a bar with writes; one without says
        // only what it is.
        let head = if empty && !aborted {
            ""
        } else if aborted {
            "Transaction failed."
        } else {
            "Not committed yet: only you can see this."
        };
        // An agent waiting on it (its lock wait, board LK): the bar names
        // it and its step, in bold, instead.
        let waiting = self.commit_waiter.as_ref().map(|(agent, step)| commit_wait_text(agent, step.as_deref(), aborted));
        // The waiting words are the whole bar, in bold.
        let (head, body) = match waiting {
            Some(text) => (text, String::new()),
            None => (head.to_string(), summary),
        };
        // Beside its buttons, which wait: where the end under way stands.
        let esc = transactions.read(cx).esc_stops(id);
        // A Commit or Roll back waiting behind a server that isn't answering.
        let silent = transactions.read(cx).is_busy(id).then(|| ConnectionRegistry::global(cx).read(cx).user_session(id).and_then(|s| s.server_silent())).flatten();
        let told = transactions.read(cx).esc_told(id);
        let (head, body) = match esc.words() {
            // What the Stop was answered, alone: it must be read.
            _ if told.is_some() => (String::new(), told.clone().unwrap_or_default()),
            _ if silent.is_some() => {
                let stop = esc.words().map(|w| format!(" {w}.")).unwrap_or_default();
                (String::new(), format!("{}{stop}", silent.as_deref().unwrap_or_default()))
            }
            // Alone: after the summary the bar would cut it off.
            Some(words) if matches!(esc, EscStops::BreakOut | EscStops::Unanswered) => (String::new(), words.to_string()),
            Some(words) => (head, format!("{body} {words}.").trim_start().to_string()),
            // The buttons wait, and so does the person: said, until the
            // server answers.
            None if busy => ("Waiting for the server…".to_string(), String::new()),
            None => (head, body),
        };
        let rollback = transactions.clone();
        let mut bar = CommitBar::new("commit-strip", head, body)
            .left(remaining)
            .busy(busy)
            .on_roll_back(move |_, _, cx| {
                rollback.update(cx, |t, cx| {
                    t.note_press(id, cx);
                    t.rollback(id, txn_id, cx)
                })
            });
        // An aborted transaction can't commit (PostgreSQL would roll it back
        // anyway): no Commit, so nothing to keep open either.
        if !aborted {
            let commit = transactions.clone();
            bar = bar.on_commit(move |_, _, cx| {
                commit.update(cx, |t, cx| {
                    t.note_press(id, cx);
                    t.commit(id, txn_id, cx)
                })
            });
        }
        if let Some(limit) = limit {
            let keep = transactions.clone();
            bar = bar.keeps(limit, move |_, _, cx| keep.update(cx, |t, cx| t.keep_open(id, txn_id, cx)));
        }
        Some(bar.into_any_element())
    }

    // The muted "Transaction open" line that sat under Messages is gone
    // with it (phase 23). The commit strip above the output says the same
    // thing while the transaction is open, with Commit and Roll back on it
    // — a live surface, not a line behind a tab nobody opened.

    /// The strip under the output bar after a lost session (3.0a, 3.0d):
    /// what went with it and what Jnana did, with Reconnect (Manual),
    /// Try again (a failed reconnect), Show in Activity and Dismiss.
    pub(super) fn render_lost_strip(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let strip = self.lost_strip.as_ref()?;
        let theme = cx.theme().clone();
        let (mut bold, mut text) = strip.text();
        // Blue only where nothing at all was lost.
        let info = strip.is_info() && self.lost_earlier.is_empty();
        // A loss with nothing of its own, after one that had: it says only
        // that the session was lost again, never that nothing was undone.
        let again = match strip {
            LostStrip::Lost { name, at, txn: None, commit_unknown: false, manual, reconnected, .. } if !self.lost_earlier.is_empty() => {
                bold = format!("{name} lost its session again at {at}.");
                let before: Vec<String> = self.lost_earlier.iter().map(Earlier::before).collect();
                let tail = match (*reconnected, *manual) {
                    (true, _) => "",
                    (false, true) => " Reconnect to continue.",
                    (false, false) => RECONNECTING,
                };
                text = format!("{}{tail}", before.join(" "));
                true
            }
            _ => false,
        };
        if self.lost_read && matches!(strip, LostStrip::Lost { txn: None, commit_unknown: false, .. }) {
            const READ: &str = "The rows didn’t load; nothing was changed.";
            const NONE_OPEN: &str = "No transaction was open, so nothing was undone.";
            text = match text.contains(NONE_OPEN) {
                true => text.replace(NONE_OPEN, READ),
                false => format!("{READ} {text}"),
            };
        }
        let busy = self.awaiting_reconnect.is_some();
        // Never "Reconnect to continue" beside "Reconnecting…".
        if busy {
            text = text.replace(" Reconnect to continue.", RECONNECTING);
        }
        // "Jnana is reconnecting" only while it is; else the button is the
        // way back.
        let registry = ConnectionRegistry::global(cx).read(cx);
        let under_way = busy
            || self.connection(cx).is_some_and(|id| registry.worst_link(id) == Some(jnana_db::Link::Reconnecting) || registry.status(id) == ConnStatus::Connecting);
        let nobody = !under_way && text.ends_with(RECONNECTING);
        if nobody {
            text.truncate(text.len() - RECONNECTING.len());
            text.push_str(" Reconnect to continue.");
        }
        // Lost before it: said too.
        if !again {
            for earlier in &self.lost_earlier {
                text.push(' ');
                text.push_str(&earlier.too());
            }
        }
        let own_wait = self.awaiting_reconnect.is_some_and(|wait| wait.own);
        if self.awaiting_reconnect.is_some_and(|wait| wait.queued) {
            text.push_str(" Waiting for a free connection.");
        }
        // A run pressed and not sent: first, so a cut line still says it.
        if self.not_run_asked && (busy || self.waits_for_users_reconnect(cx)) {
            let why = if busy { "Not run: still reconnecting." } else { "Not run: choose Reconnect first." };
            text = format!("{bold} {text}");
            bold = why.to_string();
        }
        // Under way the button stays, disabled, saying so, also where Jnana
        // would have reconnected by itself and had none to offer.
        let button = strip.action().or((busy || nobody).then_some("Reconnect"));
        let has_txn = matches!(strip, LostStrip::Lost { txn: Some(_), .. });
        // Not while it waits: its Cancel goes with the strip.
        let dismissable = strip.action().is_none() && !busy;
        Some(
            div()
                .id("lost-strip")
                .test_support()
                .role(if info { gpui_kit::Role::Status } else { gpui_kit::Role::Alert })
                .aria_label(SharedString::from(format!("{bold} {text}")))
                .flex_none()
                .w_full()
                .text_color(theme.foreground)
                .child(Band::sub_header("lost-strip-band").tone(if info { jnana_ui::Tone::Info } else { jnana_ui::Tone::Danger }).as_bar()
                .child(
                    Icon::new(if info { AppIcon::Info } else { AppIcon::Error })
                        .small()
                        .text_color(if info { theme.info } else { theme.danger }),
                )
                // One line, so the strip stays a bar: cut short of room, the
                // whole in its tooltip (and in the strip's name).
                .child({
                    let whole = SharedString::from(format!("{bold} {text}"));
                    let said = gpui_kit::StyledText::new(whole.clone()).with_highlights([(
                        0..bold.len(),
                        gpui_kit::HighlightStyle { font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() },
                    )]);
                    cut_line("lost-strip-words", whole).child(said)
                })
                .child(
                    h_flex()
                        .flex_none()
                        .gap_1p5()
                        .when(has_txn, |row| {
                            row.child(
                                Button::new("lost-strip-activity")
                                    .outline()
                                    .small()
                                    .label("Show in Activity")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        // The transaction's statements are
                                        // blocks in this tab's Activity.
                                        this.front_activity(cx);
                                    })),
                            )
                        })
                        .children(button.map(|label| {
                            // Under way, it says so.
                            let label = if busy { "Reconnecting\u{2026}" } else { label };
                            Button::new("lost-strip-reconnect")
                                .primary()
                                .small()
                                .label(label)
                                .disabled(busy)
                                .on_click(cx.listener(|this, _, window, cx| this.reconnect(false, window, cx)))
                        }))
                        .when(own_wait, |row| {
                            row.child(
                                Button::new("lost-strip-cancel")
                                    .outline()
                                    .small()
                                    .label("Cancel")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.cancel_own_reconnect(cx);
                                    })),
                            )
                        })
                        .when(dismissable, |row| {
                            row.child(
                                jnana_ui::IconButton::new("lost-strip-dismiss", AppIcon::Close, "Dismiss")
                                    .on_click(cx.listener(|this, _, _, cx| this.dismiss_lost_strip(cx))),
                            )
                        }),
                ))
                .into_any_element(),
        )
    }

    /// The panel above the editor after a reconnect that did not restore
    /// the user's settings or temporary tables (3.0c), with Replay
    /// settings and Dismiss; during and after Replay, each setting's mark.
    pub(super) fn render_not_restored(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let panel = self.not_restored.as_ref()?;
        let theme = cx.theme().clone();
        let mono = theme.mono_font_family.clone();
        let replay_title = panel.replay_title();
        let title = replay_title.clone().unwrap_or_else(|| panel.title());
        let refused = matches!(&panel.replay, Replay::Done(r) if r.iter().any(|(_, e)| e.is_some())) || panel.replay == Replay::Stale;
        let done_ok = matches!(&panel.replay, Replay::Done(_)) && !refused;
        let rows: Vec<(String, Option<String>, &'static str)> = match &panel.replay {
            Replay::Done(results) => results.iter().map(|(sql, e)| (sql.clone(), e.clone(), if e.is_some() { "err" } else { "ok" })).collect(),
            Replay::Running => panel.settings.iter().map(|sql| (sql.clone(), None, "run")).collect(),
            Replay::Idle => panel.settings.iter().map(|sql| (sql.clone(), None, "")).collect(),
            Replay::Stale => Vec::new(),
        };
        let hidden = if panel.expanded || !matches!(panel.replay, Replay::Idle) { 0 } else { rows.len().saturating_sub(SHOWN_SETTINGS) };
        let shown = rows.len() - hidden;
        let can_replay = matches!(panel.replay, Replay::Idle) && !panel.settings.is_empty();
        let stale = panel.replay == Replay::Stale;
        let statements = panel.settings.join("\n");
        let foot = panel.foot();
        let list = (!rows.is_empty() && !done_ok).then(|| {
            v_flex()
                .id("not-restored-list")
                .gap_0p5()
                .mr_1p5()
                .px_2()
                .py_1p5()
                .rounded_md()
                .font_family(mono.clone())
                .bg(theme.background)
                .border_1()
                .border_color(theme.border)
                .children(rows.into_iter().take(shown).enumerate().map(|(i, (sql, err, mark))| {
                    let lead: AnyElement = match mark {
                        "ok" => Icon::new(AppIcon::Success).xsmall().text_color(theme.success).into_any_element(),
                        "err" => Icon::new(AppIcon::Error).xsmall().text_color(theme.danger).into_any_element(),
                        "run" => div().text_color(theme.muted_foreground).child("·").into_any_element(),
                        _ => div().text_color(theme.muted_foreground).child(SharedString::from((i + 1).to_string())).into_any_element(),
                    };
                    v_flex()
                        .child(
                            h_flex()
                                .gap(rems(0.6667))
                                .child(h_flex().w(rems(0.8)).flex_none().justify_end().child(lead))
                                .child(div().min_w_0().truncate().child(SharedString::from(sql))),
                        )
                        .children(err.map(|e| {
                            div()
                                .pl(rems(1.4667))
                                .font_family(theme.font_family.clone())
                                .text_color(theme.danger)
                                .child(SharedString::from(e))
                        }))
                }))
                .when(hidden > 0, |list| {
                    list.child(
                        Button::new("not-restored-more")
                            .link()
                            .xsmall()
                            .label(SharedString::from(format!("Show {hidden} more")))
                            .on_click(cx.listener(|this, _, _, cx| this.expand_not_restored(cx))),
                    )
                })
        });
        Some(
            v_flex()
                .id("not-restored")
                .test_support()
                .role(gpui_kit::Role::Status)
                .aria_label(SharedString::from(title.clone()))
                .flex_none()
                .gap_1p5()
                .pt_1p5()
                .pr_1p5()
                .pb(rems(0.6667))
                .pl_3()
                .text_xs()
                .text_color(theme.foreground)
                .bg(jnana_ui::tokens::primary_tint(cx))
                .border_b_1()
                .border_color(theme.border)
                .child(
                    h_flex()
                        .justify_between()
                        .gap_2()
                        .min_h(rems(1.7333))
                        .child(
                            h_flex()
                                .min_w_0()
                                .gap_2()
                                .child(match &panel.replay {
                                    Replay::Running => Spinner::new().small().primary().into_any_element(),
                                    _ => Icon::new(AppIcon::Reconnect).small().text_color(theme.link).into_any_element(),
                                })
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .when(done_ok, |d| d.text_color(theme.success).font_weight(FontWeight::MEDIUM))
                                        .when(refused, |d| d.font_weight(FontWeight::MEDIUM))
                                        .child(SharedString::from(title)),
                                ),
                        )
                        .child(
                            h_flex()
                                .flex_none()
                                .gap_1p5()
                                .when(can_replay, |row| {
                                    row.child(
                                        Button::new("not-restored-replay")
                                            .primary()
                                            .small()
                                            .label("Replay settings")
                                            .tooltip("Run these on the new session, in order")
                                            .on_click(cx.listener(|this, _, window, cx| this.replay_settings(window, cx))),
                                    )
                                })
                                .when(stale, |row| {
                                    row.child(
                                        Button::new("not-restored-copy")
                                            .outline()
                                            .small()
                                            .label("Copy statements")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.drop_large_copy(cx);
                                                cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(statements.clone()));
                                            })),
                                    )
                                })
                                .child(
                                    Button::new("not-restored-dismiss")
                                        .ghost()
                                        .small()
                                        .label("Dismiss")
                                        .disabled(panel.replay == Replay::Running)
                                        .on_click(cx.listener(|this, _, _, cx| this.dismiss_not_restored(cx))),
                                ),
                        ),
                )
                .children(list)
                .children(foot.map(|f| div().text_color(theme.muted_foreground).child(SharedString::from(f))))
                .into_any_element(),
        )
    }

    /// "Now on Ledger, which is read only: the two saved copies were
    /// merged." above the editor, with Dismiss (phase 15c), in the session
    /// notice's style.
    pub(super) fn render_merge_note(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let text = self.merge_note.clone()?;
        let theme = cx.theme().clone();
        Some(
            div()
                .id("merge-notice")
                .test_support()
                .role(gpui_kit::Role::Status)
                .aria_label(text.clone())
                .flex_none()
                .w_full()
                .text_color(theme.foreground)
                .child(
                    Band::sub_header("merge-notice-band")
                        .tone(jnana_ui::Tone::Info)
                        .as_bar()
                        .child(cut_line("merge-notice-words", text.clone()).child(text))
                        .child(
                            jnana_ui::IconButton::new("merge-notice-dismiss", AppIcon::Close, "Dismiss")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.merge_note = None;
                                    cx.notify();
                                })),
                        ),
                )
                .into_any_element(),
        )
    }

    /// "Reconnected to nfs-prod. Your last statement did not run; run it
    /// again." above the editor, with Run again and Dismiss.
    /// The strip while this tab's connection waits for an answer to its SSH
    /// tunnel's question (boards `ssh-new-server`, `ssh-server-asks`).
    pub(super) fn render_ssh_strip(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let connection = self.connection(cx)?;
        let asks = jnana_connections::SshAsks::try_global(cx)?;
        let Some(waiting) = asks.read(cx).of_profile(connection).cloned() else {
            // Nothing waits: a connect refused for a changed key says so,
            // with both fingerprints and nothing to press on with.
            let failed = matches!(ConnectionRegistry::global(cx).read(cx).status(connection), ConnStatus::Failed(_));
            return failed.then(|| jnana_connections::changed_key_box(connection, cx)).flatten();
        };
        // While it connects, the window's box over the tabs asks it, at its
        // step (`jnana_connections::ConnectBox`): not twice.
        let registry = ConnectionRegistry::global(cx).read(cx);
        if waiting.live && registry.status(connection) == ConnStatus::Connecting && registry.connect_steps(connection).is_some() {
            return None;
        }
        let lost = ConnectionRegistry::global(cx).read(cx).connection_lost(connection);
        let held = asks.read(cx).held(waiting.id);
        let words = SharedString::from(jnana_connections::ssh_strip_words(&waiting, lost, held));
        let id = waiting.id;
        Some(
            div()
                .id("ssh-strip")
                .test_support()
                .role(gpui_kit::Role::Alert)
                .aria_label(words.clone())
                .flex_none()
                .w_full()
                .child(
                    Band::sub_header("ssh-strip-band")
                        .tone(jnana_ui::Tone::Warning)
                        .as_bar()
                        .child(StateMark::new(MarkKind::Waiting).tight())
                        .child(div().flex_1().min_w_0().text_xs().child(words))
                        .child(
                            Button::new("ssh-strip-answer")
                                .outline()
                                .xsmall()
                                .label(jnana_connections::ssh_button_words(&waiting))
                                .on_click(move |_, window, cx| jnana_connections::answer_ssh_wait(id, window, cx)),
                        ),
                )
                .into_any_element(),
        )
    }

    pub(super) fn render_session_notice(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        // Nothing else says it: a table tab reconnecting with no strip. It
        // goes with the wait.
        if self.is_table_tab() && self.lost_strip.is_none() && self.not_run_asked && self.awaiting_reconnect.is_some() {
            let words = "Not run: still reconnecting.";
            return Some(
                div()
                    .id("session-not-run")
                    .test_support()
                    .role(gpui_kit::Role::Status)
                    .aria_label(words)
                    .flex_none()
                    .w_full()
                    .child(Band::sub_header("session-not-run-band").tone(jnana_ui::Tone::Info).as_bar().words(words, None))
                    .into_any_element(),
            );
        }
        let text = self.notice.clone()?;
        let theme = cx.theme().clone();
        Some(
            div()
                .id("session-notice")
                .test_support()
                .role(gpui_kit::Role::Status)
                .aria_label(text.clone())
                .flex_none()
                .w_full()
                .text_color(theme.foreground)
                .child(Band::sub_header("session-notice-band").tone(jnana_ui::Tone::Info).as_bar()
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_2()
                        .child(Icon::new(AppIcon::Reconnect).small().text_color(theme.link))
                        .child(cut_line("session-notice-words", text.clone()).child(text)),
                )
                .child(
                    h_flex()
                        .flex_none()
                        .gap_1p5()
                        .child(
                            Button::new("session-notice-run")
                                .outline()
                                .small()
                                .label("Run again")
                                .on_click(cx.listener(|this, _, window, cx| this.run_again(window, cx))),
                        )
                        .child(
                            jnana_ui::IconButton::new("session-notice-dismiss", AppIcon::Close, "Dismiss")
                                .on_click(cx.listener(|this, _, _, cx| this.dismiss_session_notice(cx))),
                        ),
                ))
                .into_any_element(),
        )
    }
}

/// A strip's words on one line, giving way before its buttons: cut with "…"
/// short of room, `whole` on hover.
fn cut_line(id: &'static str, whole: SharedString) -> gpui_kit::Stateful<gpui_kit::Div> {
    div()
        .id(id)
        .flex_1()
        .min_w_0()
        .truncate()
        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(whole.clone()).build(window, cx))
}

/// The Commit bar while an agent waits on the transaction: "Qa21Bot is
/// waiting for your Commit or Roll back · Bump row 1" (only Roll back
/// when it failed), as in its terminal.
fn commit_wait_text(agent: &str, step: Option<&str>, failed: bool) -> String {
    let what = if failed { "Roll back" } else { "Commit or Roll back" };
    match step.filter(|s| !s.is_empty()) {
        Some(step) => format!("{agent} is waiting for your {what} · {step}"),
        None => format!("{agent} is waiting for your {what}"),
    }
}

/// The body of a rollback Jnana or the server made by itself, when agents
/// wrote in that transaction: "Claude Code’s writes in it were not
/// committed." `None` when only the user wrote.
fn agents_rolled_back(writers: &[Option<String>]) -> Option<String> {
    let mut agents: Vec<&str> = Vec::new();
    for agent in writers.iter().flatten() {
        if !agents.contains(&agent.as_str()) {
            agents.push(agent);
        }
    }
    (!agents.is_empty()).then(|| format!("{}’s writes in it were not committed.", agents.join(" and ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rollback_by_itself_names_the_agents_writes() {
        assert_eq!(agents_rolled_back(&[None]), None);
        assert_eq!(
            agents_rolled_back(&[Some("Claude Code".into()), None, Some("Claude Code".into())]).as_deref(),
            Some("Claude Code’s writes in it were not committed.")
        );
    }

    #[test]
    fn a_waiting_agent_is_named_with_its_step() {
        assert_eq!(commit_wait_text("Qa21Bot", Some("Bump row 1"), false), "Qa21Bot is waiting for your Commit or Roll back · Bump row 1");
        assert_eq!(commit_wait_text("Qa21Bot", None, false), "Qa21Bot is waiting for your Commit or Roll back");
        assert_eq!(commit_wait_text("Qa21Bot", Some(""), true), "Qa21Bot is waiting for your Roll back");
    }

    fn lost(txn: Option<(u64, usize, u64)>, manual: bool, production: bool, reconnected: bool) -> LostStrip {
        LostStrip::Lost {
            name: "nfs-prod".into(),
            at: "14:32".into(),
            txn: txn.map(|(id, n, rows)| (TxnId::for_test(id), n, rows)),
            manual,
            production,
            reconnected,
            commit_unknown: false,
            run_since: false,
        }
    }

    #[test]
    fn the_lost_strip_says_what_was_lost_and_what_jnana_did() {
        let mut s = lost(Some((8, 1, 1)), false, false, false);
        assert!(s.text().1.ends_with("so its 1 write (1 row) is undone. Jnana is reconnecting."), "{:?}", s.text());
        if let LostStrip::Lost { run_since, .. } = &mut s {
            *run_since = true;
        }
        assert!(s.text().1.ends_with("so its 1 write (1 row) is undone."), "a run went out since: {:?}", s.text());
        let s = lost(None, true, true, false);
        assert_eq!(
            s.text(),
            (
                "nfs-prod lost its session at 14:32.".into(),
                "Production reconnects only when you choose. No transaction was open, so nothing was undone.".into()
            )
        );
        assert_eq!(s.action(), Some("Reconnect"));
        let s = lost(Some((12, 2, 7)), true, true, false);
        assert_eq!(
            s.text(),
            (
                "Transaction 12 was rolled back by the server.".into(),
                "nfs-prod lost its session, so its 2 writes (7 rows) are undone. Reconnect to continue.".into()
            )
        );
        let s = lost(Some((7, 3, 42)), false, false, true);
        assert_eq!(
            s.text().1,
            "nfs-prod lost its session at 14:32, so its 3 writes (42 rows) are undone. Jnana reconnected; nothing has run since."
        );
        assert_eq!(s.action(), None);
        assert!(!s.is_info());
        assert!(lost(Some((3, 1, 1)), false, false, true).text().1.contains("its 1 write (1 row) is undone."));
        // A COMMIT in flight: unknown, never "undone".
        let mut s = lost(Some((9, 3, 42)), false, false, true);
        if let LostStrip::Lost { commit_unknown, .. } = &mut s {
            *commit_unknown = true;
        }
        assert_eq!(
            s.text(),
            (
                "Transaction 9 may or may not be committed.".into(),
                "nfs-prod lost its session at 14:32 while COMMIT ran, with its 3 writes (42 rows). Check the data before you redo any of it. Jnana reconnected; nothing has run since.".into()
            )
        );
        let s = lost(None, false, false, true);
        assert!(s.is_info());
        assert_eq!(s.text().0, "nfs-prod lost its session and reconnected.");
    }

    #[test]
    fn the_not_restored_panel_counts_what_replay_restored() {
        let mut p = NotRestored {
            name: "nfs-uat".into(),
            epoch: Epoch::for_test(2),
            settings: vec!["SET ROLE r".into(), "SET TIME ZONE 'UTC'".into(), "SET search_path TO nfs".into(), "SET x = 1".into()],
            temp: vec!["tmp_a".into(), "tmp_b".into()],
            expanded: false,
            replay: Replay::Idle,
        };
        assert_eq!(p.title(), "Reconnected to nfs-uat. 4 session settings and 2 temporary tables weren’t restored.");
        assert_eq!(p.replay_title(), None);
        p.replay = Replay::Running;
        assert_eq!(p.replay_title().as_deref(), Some("Replaying 4 settings on nfs-uat…"));
        p.replay = Replay::Done(p.settings.iter().map(|s| (s.clone(), None)).collect());
        assert_eq!(p.replay_title().as_deref(), Some("✓ Restored 4 settings on nfs-uat."));
        assert_eq!(p.foot().as_deref(), Some("Temporary tables tmp_a and tmp_b are still gone."));
        p.replay = Replay::Stale;
        assert_eq!(p.replay_title().as_deref(), Some("Nothing was replayed."));
        assert_eq!(
            p.foot().as_deref(),
            Some("nfs-uat lost its session again before Replay ran. Run the settings yourself if you still need them.")
        );
        p.settings.truncate(1);
        p.temp.clear();
        p.replay = Replay::Idle;
        assert_eq!(p.title(), "Reconnected to nfs-uat. 1 session setting wasn’t restored.");
    }

    #[test]
    fn the_notice_says_nothing_ran() {
        assert_eq!(
            reconnected_text("nfs-prod"),
            "Reconnected to nfs-prod. Your last statement did not run; run it again."
        );
    }
}
