//! A terminal whose own connection isn't open (canvas "terminal not
//! connected", approved 10 Dec 2026). The recovery lives where you type: the
//! prompt line becomes the not-connected prompt (a muted "Not connected"
//! pill holding the one or two actions that fix it, a dimmed caret, a
//! placeholder that says what to do). Only the failure line takes the
//! state's colour (red: Password refused, ochre: Not answering); the
//! server's own lines stay muted. After it connects again the failure stays
//! above as muted history, with a green "Connected" line.
//!
//! Rules (the user's answers, approved with the canvas):
//! - One word for the retry: Try again.
//! - Password refused: Enter password… (the sidebar's own prompt, opened by
//!   the app) and Try again. Not answering: Try again, and "Start the
//!   server, then Try again.".
//! - Focusing the prompt retries only when the server wasn't answering;
//!   a refused password is never sent again by a click or a tab switch.
//! - ↵ with SQL while not connected: nothing runs, the SQL stays, a line
//!   under the prompt says why.
//! - Production waiting for Connect is not a failure.
//! - An agent's reconnect (boards f1–f3) runs from the app; the tab draws it
//!   ([`TerminalTab::set_agent_reconnect`], [`TerminalTab::push_status_line`]).

use std::time::{Duration, SystemTime};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, Context, FontWeight, Hsla, IntoElement as _, ParentElement as _, SharedString, Styled as _, Task, Window, div, rems};
use jnana_connections::{ConnStatus, ConnectionRegistry};
use jnana_db::SessionEnd;

use jnana_ui::StatusDot;
use jnana_ui::status::{ConnAction, ConnState, StatusMark};

use super::{Link, LinkState, TerminalEvent, TerminalTab};

/// Why the terminal's own connection isn't open, in the sidebar's words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Offline {
    /// The server refused the sign-in (red). Never retried by itself.
    PasswordRefused,
    /// The server didn't answer (ochre).
    NotAnswering,
    /// Any other failed open (red, "Couldn’t connect").
    Other,
    /// Its open session was found lost (red, "Session lost", the
    /// sidebar's words): the server ended it or the network dropped.
    SessionLost,
}

/// How every line about a lost session starts.
const LOST_LEAD: &str = "Session lost: ";

/// What the opening lines say for a session lost as `end` tells.
pub(crate) fn lost_line(end: Option<&SessionEnd>) -> String {
    let why = match end {
        Some(end) if *end != SessionEnd::Unknown => end.why(),
        _ => "the server ended this terminal’s session, or the network dropped".into(),
    };
    format!("{LOST_LEAD}{}. Nothing runs on it; Reconnect opens a new one.", why.trim_end_matches('.'))
}

impl Offline {
    /// The kind of the open error `error`, as the sidebar tells it.
    pub fn of(error: &str) -> Self {
        if error.starts_with(LOST_LEAD) {
            Offline::SessionLost
        } else if jnana_ui::status::is_not_answering(error) {
            Offline::NotAnswering
        } else if jnana_ui::status::is_refused_sign_in(error) && !jnana_ui::status::no_password_mends(error) {
            Offline::PasswordRefused
        } else {
            Offline::Other
        }
    }

    /// The header's word for it (the sidebar's).
    pub fn words(self) -> &'static str {
        match self {
            Offline::PasswordRefused => "Password refused",
            Offline::NotAnswering => "Not answering",
            Offline::Other => "Can’t connect",
            Offline::SessionLost => "Session lost",
        }
    }
}

/// An agent reconnecting this terminal (board f1), set by the app for the
/// length of its attempts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentReconnect {
    pub agent: SharedString,
    pub attempt: u8,
    pub of: u8,
    pub why: SharedString,
}

/// A connection line's tone (after the opening lines).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusTone {
    Muted,
    Normal,
    Success,
}

/// The failure the opening lines show: the latest failed open. `past` once
/// the terminal connected again (muted history).
#[derive(Debug, Clone)]
pub(crate) struct ConnFailure {
    text: String,
    kind: Offline,
    past: bool,
}

/// The tab's not-connected state.
#[derive(Default)]
pub(crate) struct OfflineState {
    failure: Option<ConnFailure>,
    failed_at: Option<SystemTime>,
    /// Lines after the opening lines: Connected, Reconnecting with the new
    /// password…, an agent's attempts.
    lines: Vec<(u64, String, StatusTone)>,
    next_line: u64,
    /// The user's Try again (or a focus while not answering) is opening.
    retrying: bool,
    agent: Option<AgentReconnect>,
    /// Under the prompt: why ↵ didn't run (decision 4).
    note: Option<String>,
    /// The saved password changed since the last refusal (the app says so).
    password_changed: bool,
    /// The agent's attempt in flight: what to go back to on Stop.
    attempt: Option<Attempt>,
    /// Stopped: a connect elsewhere doesn't reopen the terminal by itself
    /// until the user acts (Try again, Enter password…, focus) or a new
    /// attempt.
    stopped: bool,
    /// The placeholder the prompt shows now.
    placeholder: Option<&'static str>,
    /// What the strip says for the agent instead of its usual copy
    /// ("reconnected this terminal at 16:45 and is working in it.").
    strip_note: Option<String>,
}

impl OfflineState {
    fn push_line(&mut self, text: String, tone: StatusTone) -> u64 {
        self.next_line += 1;
        self.lines.push((self.next_line, text, tone));
        self.next_line
    }

    /// An agent's reconnect is on: a focus doesn't retry under it.
    pub(super) fn agent_reconnecting(&self) -> bool {
        self.agent.is_some()
    }

    /// A focus retries (the server wasn't answering): the prompt says
    /// Reconnecting… as for Try again.
    pub(super) fn retrying_from_focus(&mut self) {
        self.retrying = true;
        self.note = None;
        self.stopped = false;
    }
}

/// An agent's reconnect attempt in flight.
#[derive(Debug, Clone)]
struct Attempt {
    /// The failure before it, verbatim.
    previous: String,
    /// This attempt started the registry's connect (it was failed or idle).
    started_connect: bool,
}

/// What [`TerminalTab::cancel_agent_open`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CancelOpen {
    /// No attempt was in flight.
    Nothing,
    /// The open (and the connect it started) was cancelled.
    Cancelled,
    /// It had already opened: closed at once.
    Closed,
}

/// What the prompt line is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PromptMode {
    Live,
    /// Production restored, waiting for the header's Connect.
    Held,
    Down(Offline),
    /// The user's Try again is opening.
    Retrying,
    Agent(AgentReconnect),
}

/// How often [`TerminalTab::reconnect_attempt`] looks at the open.
const ATTEMPT_POLL: Duration = Duration::from_millis(100);

impl TerminalTab {
    /// Why the terminal's own connection isn't open, if it failed: its own
    /// open failed, or its connection failed to connect.
    pub fn offline(&self, cx: &App) -> Option<Offline> {
        self.offline_error(cx).map(|e| Offline::of(&e))
    }

    /// Why the terminal's session ended, when it has one and one did.
    pub fn session_end(&self) -> Option<SessionEnd> {
        match &self.link {
            Link::Open { session, .. } => session.snapshot().ended,
            _ => None,
        }
    }

    fn offline_error(&self, cx: &App) -> Option<String> {
        #[cfg(feature = "test-support")]
        if self.simulated.is_some() {
            return None;
        }
        if self.session_lost() {
            return Some(lost_line(self.session_end().as_ref()));
        }
        match &self.link {
            Link::Failed(m) => Some(m.clone()),
            Link::Waiting | Link::Closed if !self.held => match ConnectionRegistry::global(cx).read(cx).status(self.connection) {
                ConnStatus::Failed(m) => Some(m),
                _ => None,
            },
            _ => None,
        }
    }

    /// Whether the prompt is not live (not connected, reconnecting, or a
    /// Production terminal waiting for Connect).
    pub fn not_connected(&self, cx: &App) -> bool {
        self.prompt_mode(cx) != PromptMode::Live
    }

    pub(crate) fn prompt_mode(&self, cx: &App) -> PromptMode {
        #[cfg(feature = "test-support")]
        if self.simulated.is_some() {
            return PromptMode::Live;
        }
        if self.held {
            return PromptMode::Held;
        }
        if self.session().is_some() && !self.session_lost() {
            return PromptMode::Live;
        }
        if let Some(a) = &self.offline.agent {
            return PromptMode::Agent(a.clone());
        }
        // ER12 (QA Run 12 continued, defect 11): any open in flight, the
        // first one included (an agent's open_terminal, a new terminal),
        // shows its state in the margin and "Opening …" in the prompt; the
        // prompt never looks live before it is.
        if self.is_opening() {
            return PromptMode::Retrying;
        }
        match self.offline(cx) {
            Some(kind) => PromptMode::Down(kind),
            None => PromptMode::Live,
        }
    }

    /// When the terminal's own open last failed (the app's refused_at).
    pub fn open_failed_at(&self) -> Option<SystemTime> {
        self.offline.failed_at
    }

    /// Whether the saved password changed since the last refusal.
    pub fn password_changed_since_refusal(&self) -> bool {
        self.offline.password_changed
    }

    /// The link failed with `message`: the failure lines show it.
    pub(super) fn fail_link(&mut self, message: String) {
        let message = with_changed_key(message, jnana_db::ssh_changed_key(self.connection));
        let kind = Offline::of(&message);
        self.offline.failure = Some(ConnFailure { text: message.clone(), kind, past: false });
        self.offline.failed_at = Some(SystemTime::now());
        self.offline.retrying = false;
        if kind == Offline::PasswordRefused {
            self.offline.password_changed = false;
        }
        self.link = Link::Failed(message);
    }

    /// The terminal's own connection opened: a failure before it stays as
    /// history, and one green line says so (unless an agent reconnects: its
    /// own line says it).
    pub(super) fn link_opened(&mut self) {
        let failed = self.offline.failure.as_mut().filter(|f| !f.past);
        let Some(f) = failed else {
            self.offline.retrying = false;
            return;
        };
        f.past = true;
        self.offline.retrying = false;
        self.offline.note = None;
        if self.offline.agent.is_none() {
            let at = chrono::Local::now().format("%H:%M").to_string();
            let pid = self.session().map(|s| s.server_info().session_id).filter(|p| !p.is_empty());
            self.offline.push_line(connected_text(&at, pid.as_deref()), StatusTone::Success);
        }
    }

    /// Try again (the prompt's button): opens the terminal's connection
    /// again, connecting its connection first when that failed. The user's
    /// own choice, so a refused password is sent again too.
    pub fn try_again(&mut self, cx: &mut Context<Self>) {
        if self.held || (self.session().is_some() && !self.session_lost()) {
            return;
        }
        // A lost session is dropped (closed); a new one opens.
        if matches!(self.link, Link::Failed(_)) || self.session_lost() {
            self.drop_lost_or_failed();
        }
        self.offline.retrying = true;
        self.offline.note = None;
        self.offline.stopped = false;
        self.ensure_open(cx);
        cx.emit(TerminalEvent::StateChanged);
        cx.notify();
    }

    /// Esc while the terminal's connection opens and nothing runs (QA Run
    /// 12, item 4): an agent's reconnect is stopped as its Stop does; any
    /// other open is dropped, the connect it started is cancelled, and the
    /// terminal says so (an agent's open_terminal waiting on it hears the
    /// same, at once). Whether there was an open to stop.
    pub(super) fn stop_opening(&mut self, cx: &mut Context<Self>) -> bool {
        let name = self.connection_name(cx);
        self.stop_open(stopped_text(&name), cx)
    }

    /// The user's Cancel on the connect this terminal waits for (the
    /// connection header's): as Esc stops an open, said as a cancel, with
    /// Connect to open it again. Nothing for a terminal that waits for none.
    pub fn connect_cancelled(&mut self, cx: &mut Context<Self>) {
        if matches!(self.link, Link::Waiting) {
            let name = self.connection_name(cx);
            self.stop_open(cancelled_text(&name), cx);
        }
    }

    /// Whether its open ended because the user cancelled the connect.
    pub fn cancelled_by_user(&self) -> bool {
        matches!(&self.link, Link::Failed(m) if m.starts_with(CANCELLED_LEAD))
    }

    fn stop_open(&mut self, said: String, cx: &mut Context<Self>) -> bool {
        if !self.is_opening() {
            return false;
        }
        if self.offline.agent.is_some() {
            cx.emit(TerminalEvent::StopAgentReconnect);
            return true;
        }
        // Board CS4 (QA Run 12 continued, defect 4): the connect it waits on
        // stops too, whoever started it (an agent's open_terminal starts it
        // from the app), so the switcher and the status bar stop saying
        // Connecting… at the same moment as the terminal.
        if matches!(self.link, Link::Waiting) {
            let id = self.connection;
            ConnectionRegistry::global(cx).update(cx, |r, cx| r.cancel_connect(id, cx));
        }
        // Dropping the open task drops the open (a session that opens late
        // is closed).
        self.fail_link(said);
        self.offline.stopped = true;
        self.connect_since = None;
        cx.emit(TerminalEvent::StateChanged);
        cx.notify();
        true
    }

    /// Back to Closed from a failed open, or from a lost session (dropped:
    /// its transaction already ended with it), so a new open can start.
    pub(super) fn drop_lost_or_failed(&mut self) {
        if self.session_lost() {
            self.console.txn_ended();
        }
        self.link = Link::Closed;
    }

    /// Whether focusing the prompt may retry: only when the server wasn't
    /// answering (decision 3); a refused password is never sent again.
    pub(super) fn focus_may_retry(&self, cx: &App) -> bool {
        matches!(self.offline(cx), None | Some(Offline::NotAnswering))
    }

    /// The connection connected elsewhere (the sidebar, Enter password…)
    /// while this terminal's open had failed: open it again, saying so.
    pub(super) fn connection_back(&mut self, cx: &mut Context<Self>) {
        let Link::Failed(_) = &self.link else { return };
        // After a Stop it waits for the user (or a new attempt).
        if self.offline.stopped {
            return;
        }
        if self.offline.failure.as_ref().is_some_and(|f| f.kind == Offline::PasswordRefused && !f.past) {
            let at = chrono::Local::now().format("%H:%M").to_string();
            self.offline.push_line(format!("Reconnecting with the new password… {at}"), StatusTone::Normal);
        }
        self.try_again(cx);
    }

    /// One reconnect for an agent (board f1): as Try again. Ok(the session's
    /// pid) once it opened, Err(the open error, verbatim) when it failed. It
    /// never asks for or enters a password.
    pub fn reconnect_attempt(&mut self, cx: &mut Context<Self>) -> Task<Result<String, String>> {
        if self.held {
            let name = self.connection_name(cx);
            return Task::ready(Err(format!("{name} waits for Connect.")));
        }
        // A lost session is not connected: the attempt opens a new one.
        if !self.session_lost()
            && let Some(pid) = self.session().map(|s| s.server_info().session_id)
        {
            return Task::ready(Ok(pid));
        }
        // What Stop goes back to: the failure before, and whether this
        // attempt starts the registry's connect.
        let previous = self.offline_error(cx).or_else(|| self.offline.failure.as_ref().filter(|f| !f.past).map(|f| f.text.clone()));
        let before = ConnectionRegistry::global(cx).read(cx).status(self.connection);
        if matches!(self.link, Link::Failed(_)) || self.session_lost() {
            self.drop_lost_or_failed();
        }
        self.offline.note = None;
        self.offline.stopped = false;
        self.ensure_open(cx);
        let started_connect = !matches!(before, ConnStatus::Connecting | ConnStatus::Connected) && matches!(self.link, Link::Waiting);
        self.offline.attempt = previous.map(|previous| Attempt { previous, started_connect });
        cx.emit(TerminalEvent::StateChanged);
        cx.notify();
        cx.spawn(async move |this, cx| {
            loop {
                let state = this.read_with(cx, |t, cx| {
                    if let Some(s) = t.session() {
                        return Some(Ok(s.server_info().session_id));
                    }
                    match &t.link {
                        Link::Failed(m) => Some(Err(m.clone())),
                        Link::Opening(_) | Link::Waiting => match ConnectionRegistry::global(cx).read(cx).status(t.connection) {
                            ConnStatus::Failed(m) if matches!(t.link, Link::Waiting) => Some(Err(m)),
                            _ => None,
                        },
                        Link::Closed => Some(Err("Not connected.".to_string())),
                        Link::Open { .. } => None,
                    }
                });
                match state {
                    Ok(Some(done)) => return done,
                    Ok(None) => cx.background_executor().timer(ATTEMPT_POLL).await,
                    Err(_) => return Err("The terminal closed.".to_string()),
                }
            }
        })
    }

    /// Stop on an agent's reconnect: an open still in flight must not leave
    /// the terminal connected. Opening: the open is dropped. Waiting on the
    /// connect this attempt started: that connect is cancelled too (a
    /// connect already running before it is left alone). Opened after Stop:
    /// closed at once, and `landed_line` says so. Each goes back to the
    /// failure before the attempt; a connect elsewhere then doesn't reopen
    /// the terminal until the user acts.
    pub fn cancel_agent_open(&mut self, landed_line: String, cx: &mut Context<Self>) -> CancelOpen {
        let Some(attempt) = self.offline.attempt.take() else { return CancelOpen::Nothing };
        let done = match &self.link {
            Link::Opening(_) => CancelOpen::Cancelled,
            Link::Waiting => {
                if attempt.started_connect {
                    let id = self.connection;
                    ConnectionRegistry::global(cx).update(cx, |r, cx| r.cancel_connect(id, cx));
                }
                CancelOpen::Cancelled
            }
            Link::Open { .. } => {
                self.offline.push_line(landed_line, StatusTone::Muted);
                self.console.txn_ended();
                CancelOpen::Closed
            }
            Link::Closed | Link::Failed(_) => {
                self.offline.stopped = true;
                return CancelOpen::Nothing;
            }
        };
        // Dropping the open task (or the session) cancels (or closes) it.
        self.link = Link::Failed(attempt.previous.clone());
        if let Some(f) = self.offline.failure.as_mut() {
            f.past = false;
        }
        self.offline.retrying = false;
        self.offline.stopped = true;
        cx.emit(TerminalEvent::StateChanged);
        cx.notify();
        done
    }

    /// An agent's reconnect: while Some, the prompt and the strip show its
    /// attempt with Stop (board f1); None goes back to the usual prompt.
    pub fn set_agent_reconnect(&mut self, state: Option<AgentReconnect>, cx: &mut Context<Self>) {
        // Its attempts are over: a later Stop has nothing to cancel.
        if state.is_none() {
            self.offline.attempt = None;
        }
        self.offline.agent = state;
        cx.emit(TerminalEvent::StateChanged);
        cx.notify();
    }

    /// A connection line after the opening lines (an agent's attempt, its
    /// "Reconnected by …", its reconnect not run): its id, for
    /// [`Self::update_status_line`].
    pub fn push_status_line(&mut self, text: String, tone: StatusTone, cx: &mut Context<Self>) -> u64 {
        let id = self.offline.push_line(text, tone);
        cx.notify();
        id
    }

    /// Replaces line `id`'s text and tone in place (an attempt in progress
    /// becomes its outcome); nothing when it's gone.
    pub fn update_status_line(&mut self, id: u64, text: String, tone: StatusTone, cx: &mut Context<Self>) {
        if let Some(line) = self.offline.lines.iter_mut().find(|l| l.0 == id) {
            line.1 = text;
            line.2 = tone;
            cx.notify();
        }
    }

    /// The strip's words for the agent, after its name, instead of its
    /// usual copy (board f2: "reconnected this terminal at 16:45 and is
    /// working in it."); None for the usual copy.
    pub fn set_strip_note(&mut self, note: Option<String>, cx: &mut Context<Self>) {
        self.offline.strip_note = note;
        cx.notify();
    }

    pub(super) fn strip_note(&self) -> Option<&str> {
        self.offline.strip_note.as_deref()
    }

    /// ↵ with SQL while not connected (decision 4): nothing runs, the SQL
    /// stays, and a line under the prompt says why. Whether it was held.
    pub(super) fn hold_submit(&mut self, cx: &mut Context<Self>) -> bool {
        let name = self.connection_name(cx);
        let note = match self.prompt_mode(cx) {
            PromptMode::Live | PromptMode::Held => return false,
            PromptMode::Down(_) if self.cancelled_by_user() => "Not run: not connected. Connect, then ↵ runs it.".to_string(),
            PromptMode::Down(kind) => not_run_note(kind, &name),
            // QA Run 12 (1), board ER8: while it opens (Retry, Reconnect)
            // ↵ runs, as on a terminal still opening: its block waits for the
            // connection and ends by the connect deadline, saying so.
            PromptMode::Retrying => return false,
            PromptMode::Agent(a) => format!("Not run: {} is reconnecting {name}. Stop, or ↵ once the prompt is live.", a.agent),
        };
        self.offline.note = Some(note);
        cx.notify();
        true
    }

    /// The text an agent's (or any) run gets when the terminal isn't
    /// connected: it is not run, and nothing retries (the app's reconnect
    /// does, within its limits).
    pub(super) fn not_connected_attach(&self, cx: &App) -> Option<String> {
        let kind = self.offline(cx)?;
        let why = match kind {
            Offline::PasswordRefused => "password refused".to_string(),
            Offline::NotAnswering => format!("{} isn’t answering", self.connection_name(cx)),
            Offline::Other => "its connection couldn’t open".to_string(),
            Offline::SessionLost => "its session was lost; Reconnect opens a new one".to_string(),
        };
        Some(format!("{NOT_CONNECTED}: the terminal’s connection isn’t open ({why})."))
    }

    /// Keeps the prompt's placeholder with the prompt's state.
    pub(crate) fn sync_offline_placeholder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.connection_name(cx);
        let state = self.prompt_mode(cx);
        // QA pass 3: under 90 columns the live prompt's hint is cut short
        // rather than clipped mid-word.
        let text = match &state {
            PromptMode::Down(_) if self.cancelled_by_user() => Some("Connect to run SQL"),
            state => placeholder_for(state),
        };
        let text = text.or_else(|| self.narrow().then_some(NARROW_PLACEHOLDER));
        if self.offline.placeholder == text {
            return;
        }
        self.offline.placeholder = text;
        // "Opening Shop Bad…" names the connection, so it is made here.
        let shown: String = match (&state, text) {
            (PromptMode::Retrying, _) => format!("Opening {name}…"),
            (_, Some(t)) => t.to_string(),
            (_, None) => super::placeholder(self.engine).to_string(),
        };
        self.editor.update(cx, |e, cx| e.set_placeholder(shown, window, cx));
    }

    /// The failure lines of the opening lines, with their colours, and the
    /// "Start the server, then Try again." hint while not answering.
    pub(super) fn failure_lines(&self, cx: &App) -> Vec<(String, Hsla)> {
        // QA Run 12 (2): a new attempt (Retry, Reconnect, a focus, an
        // agent's reconnect) clears the last failure from the opening lines;
        // if it fails again, its own failure shows.
        if self.is_opening() {
            return Vec::new();
        }
        let theme = cx.theme();
        let (text, kind, past) = match (&self.offline.failure, self.offline_error(cx)) {
            (Some(f), _) => (f.text.clone(), f.kind, f.past),
            (None, Some(e)) => {
                let kind = Offline::of(&e);
                (e, kind, false)
            }
            (None, None) => return Vec::new(),
        };
        // An open the user stopped is no failure: its line is muted.
        let first = if past || text.starts_with(STOPPED_LEAD) {
            theme.muted_foreground
        } else {
            match kind {
                Offline::NotAnswering => theme.warning,
                Offline::PasswordRefused | Offline::Other | Offline::SessionLost => theme.danger,
            }
        };
        // A lost session never failed to open: its line says what happened.
        if kind == Offline::SessionLost {
            return vec![(text, first)];
        }
        let mut lines: Vec<(String, Hsla)> = open_error_lines(&text).into_iter().enumerate().map(|(i, l)| (l, if i == 0 { first } else { theme.muted_foreground })).collect();
        if !past && kind == Offline::NotAnswering {
            lines.push(("Start the server, then Try again.".to_string(), theme.muted_foreground));
        }
        lines
    }

    /// The lines after the opening lines, with their colours.
    pub(super) fn status_lines(&self, cx: &App) -> Vec<(String, Hsla)> {
        let theme = cx.theme();
        self.offline
            .lines
            .iter()
            .map(|(_, t, tone)| {
                let c = match tone {
                    StatusTone::Muted => theme.muted_foreground,
                    StatusTone::Normal => theme.foreground,
                    StatusTone::Success => theme.success,
                };
                (t.clone(), c)
            })
            .collect()
    }

    /// The terminal's own connection in the words, mark and actions every
    /// surface shares (board CS): the switcher and the status bar show the
    /// same state the same way. Held (Production restored) is Idle; its
    /// words are "Waiting for Connect" ([`Self::state_words`]).
    pub fn conn_state(&self, cx: &App) -> ConnState {
        if self.held {
            return ConnState::Idle;
        }
        match self.link_state() {
            // Open, and its tunnel says nothing: never "Connected".
            LinkState::Open if ConnectionRegistry::global(cx).read(cx).tunnel_silent(self.connection) => ConnState::NotAnswering,
            LinkState::Open => ConnState::Connected,
            LinkState::Lost => ConnState::Lost,
            // Row 7: its lost session being reconnected, an agent's
            // reconnect, or the user's Reconnect / Retry.
            LinkState::Connecting { .. } if self.session_reconnecting() || self.offline.agent.is_some() || self.offline.retrying => ConnState::Reconnecting,
            LinkState::Connecting { .. } => ConnState::Connecting,
            // A user's Esc is never an error (QA Run 12 continued, defect
            // 4): Not connected, muted, as the switcher and status bar say
            // once the connect is cancelled; its line and Try again stay.
            LinkState::Failed(_) if self.stopped_by_user() => ConnState::Idle,
            LinkState::Failed(m) => ConnState::Failed(m),
            LinkState::Closed => match self.offline_error(cx) {
                Some(e) => ConnState::Failed(e),
                None => ConnState::Idle,
            },
        }
    }

    /// Whether its open ended because the user pressed Esc ([`stopped_text`]).
    pub fn stopped_by_user(&self) -> bool {
        matches!(&self.link, Link::Failed(m) if m.starts_with(STOPPED_LEAD))
    }

    /// What fixes `state` here: its shared actions, but Retry after an
    /// open the user stopped (Idle's own action is a held terminal's
    /// Connect).
    pub fn conn_actions(&self, state: &ConnState) -> &'static [ConnAction] {
        if self.cancelled_by_user() {
            &[ConnAction::Connect]
        } else if self.stopped_by_user() {
            &[ConnAction::Retry]
        } else {
            state.actions()
        }
    }

    /// The terminal's own state as the shared word (board CS), for the
    /// switcher and the status bar: Waiting for Connect while held, else
    /// [`Self::conn_state`]'s word (the app fills in "ago" and "tried").
    pub fn conn_word(&self, cx: &App) -> jnana_ui::status::ConnWord {
        if self.held {
            return jnana_ui::status::ConnWord::WaitingForConnect;
        }
        self.conn_state(cx).word()
    }

    /// The words for [`Self::conn_state`]: the shared ones, but "Waiting
    /// for Connect" while held.
    pub fn state_words(&self, cx: &App) -> &'static str {
        if self.held { "Waiting for Connect" } else { self.conn_state(cx).words() }
    }

    /// The words' colour: red for Session lost and a failure, ochre for
    /// not answering, the foreground otherwise (board CS2).
    fn state_color(state: &ConnState, cx: &App) -> Hsla {
        let theme = cx.theme();
        match state {
            ConnState::Lost => theme.danger,
            s if s.is_not_answering() => theme.warning,
            ConnState::Failed(_) => theme.danger,
            ConnState::Idle => theme.muted_foreground,
            _ => theme.foreground,
        }
    }

    /// Runs one of the state's actions on this terminal (the margin's
    /// buttons; the app's switcher may call it too): Reconnect and Retry
    /// open its connection again (a lost session is dropped first), Enter
    /// password… asks for it, Connect is the held terminal's Connect.
    pub fn run_conn_action(&mut self, action: ConnAction, window: &mut Window, cx: &mut Context<Self>) {
        // The person's own press: a refused secret may be sent once more.
        ConnectionRegistry::global(cx).read(cx).send_again(self.connection);
        match action {
            ConnAction::Reconnect | ConnAction::Retry => self.try_again(cx),
            ConnAction::EnterPassword => {
                self.offline.stopped = false;
                cx.emit(TerminalEvent::EnterPassword { connection: self.connection });
            }
            ConnAction::Connect => {
                if self.held {
                    self.connect(window, cx);
                } else {
                    self.try_again(cx);
                }
            }
        }
    }

    /// The header's state (board CS): the shared state for its mark, its
    /// words, and their colour. A lost session reads "Session lost", never
    /// Connected; one being reconnected "Reconnecting…".
    pub(super) fn header_state(&self, cx: &App) -> (ConnState, &'static str, Hsla) {
        let state = self.conn_state(cx);
        let color = Self::state_color(&state, cx);
        (state, self.state_words(cx), color)
    }

    /// The prompt's margin while it isn't live (phase 18, 9): the state
    /// word in its tone, then what fixes it (Enter password… / Try again,
    /// Stop), one per line; or None for the live prompt's lines.
    pub(super) fn render_offline_lead(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme();
        let state = self.prompt_mode(cx);
        // Margin lines: Inter 12, 26 high so a button fits.
        let line = || h_flex().flex_none().items_center().h(rems(1.7333)).gap(rems(0.4)).whitespace_nowrap();
        let word = |t: SharedString, c: Hsla| div().flex_none().text_color(c).font_weight(FontWeight::MEDIUM).child(t);
        let mut lines: Vec<AnyElement> = Vec::new();
        match state {
            PromptMode::Live => return None,
            PromptMode::Held => lines.push(line().child(word("Waiting for Connect".into(), theme.muted_foreground)).into_any_element()),
            PromptMode::Down(_) => {
                // Board CS2 / ER10: the shared state word and mark, then its
                // actions (Reconnect for a lost session, Retry for a failed
                // open, Enter password… first when the password was refused).
                let shared = self.conn_state(cx);
                let color = Self::state_color(&shared, cx);
                lines.push(line().child(StatusMark::new(shared.clone())).child(word(shared.words().into(), color)).into_any_element());
                for action in self.conn_actions(&shared) {
                    let action = *action;
                    // The box over the tab has its own Try again.
                    if action == ConnAction::Retry && jnana_connections::connect_box_up(self.connection, cx) {
                        continue;
                    }
                    let id = match action {
                        ConnAction::EnterPassword => "terminal-enter-password",
                        ConnAction::Reconnect => "terminal-reconnect",
                        ConnAction::Retry => "terminal-retry",
                        ConnAction::Connect => "terminal-margin-connect",
                    };
                    // The user acts: once it works, the terminal reopens by itself.
                    lines.push(
                        line()
                            .child(Button::new(id).outline().xsmall().label(action.label()).on_click(cx.listener(move |this, _, window, cx| this.run_conn_action(action, window, cx))))
                            .into_any_element(),
                    );
                }
            }
            // CS2: Connecting and Reconnecting are the shared ochre spinner;
            // the word is the one the header says (Connecting… on a first
            // open, Reconnecting… on Retry or Reconnect).
            PromptMode::Retrying => {
                let state = match self.conn_state(cx) {
                    s @ (ConnState::Connecting | ConnState::Reconnecting) => s,
                    _ => ConnState::Reconnecting,
                };
                lines.push(line().child(StatusMark::new(state.clone())).child(word(state.words().into(), theme.warning)).into_any_element());
            }
            PromptMode::Agent(a) => {
                lines.push(line().child(StatusMark::new(ConnState::Reconnecting)).child(word(agent_pill_text(&a).into(), theme.warning)).into_any_element());
                lines.push(line().child(stop_button("terminal-agent-reconnect-stop", cx)).into_any_element());
            }
        }
        Some(v_flex().children(lines).into_any_element())
    }

    /// The line under the prompt saying why ↵ didn't run, if shown.
    #[cfg(test)]
    pub(crate) fn offline_note(&self) -> Option<&str> {
        self.offline.note.as_deref()
    }

    /// Why ↵ didn't run, under the prompt.
    pub(super) fn render_offline_note(&self, cx: &Context<Self>) -> Option<AnyElement> {
        // A ↵ held while a statement runs says so while it runs.
        let busy = self.busy_note.as_ref().filter(|_| self.running.is_some());
        let note = busy.or_else(|| self.offline.note.as_ref().filter(|_| self.session().is_none() || self.session_lost()))?;
        // Wraps at the tab's edge (Phase 15 QA D4).
        // Phase 18: ochre, as Not run reads everywhere.
        Some(div().w_full().text_color(cx.theme().warning).whitespace_normal().child(note.clone()).into_any_element())
    }

    /// The strip while an agent reconnects (board f1), in place of its
    /// usual strip: who, the attempt, why, and Stop.
    pub(super) fn render_reconnect_strip(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let a = self.offline.agent.as_ref()?;
        let theme = cx.theme();
        let name = self.connection_name(cx);
        Some(
            h_flex()
                .flex_none()
                .items_center()
                .gap_2()
                .px_4()
                .py_1()
                .border_b_1()
                .border_color(theme.border)
                .bg(theme.primary.opacity(0.07))
                .text_sm()
                .child(StatusDot::accent().ring().id("terminal-agent-reconnect-ring"))
                .child(div().flex_none().font_weight(FontWeight::MEDIUM).text_color(theme.link).child(format!("{} is reconnecting…", a.agent)))
                .child(div().flex_1().min_w_0().truncate().text_color(theme.foreground).child(agent_strip_text(a, &name)))
                .child(stop_button("terminal-agent-reconnect-stop-strip", cx).outline())
                .into_any_element(),
        )
    }
}

fn stop_button(id: &'static str, cx: &Context<TerminalTab>) -> Button {
    Button::new(id).ghost().xsmall().label("Stop").on_click(cx.listener(|_, _, _, cx| cx.emit(TerminalEvent::StopAgentReconnect)))
}

/// Whether typed `text` is the client's own (help, close the tab, clear),
/// which needs no server: it still runs while not connected. Anything
/// else (SQL, psql's \d…) waits for a connection.
pub(super) fn client_only(text: &str) -> bool {
    let first = text.trim().trim_end_matches(';').split_whitespace().next().unwrap_or("").to_ascii_lowercase();
    matches!(first.as_str(), "\\q" | "\\?" | "\\h" | "\\help" | "help" | "exit" | "quit" | "clear" | "\\!" | "\\cd" | "\\pwd" | "\\echo")
}

/// Begins an agent's failed run's block line ("Not run · not connected: …").
pub(crate) const NOT_CONNECTED: &str = "Not run · not connected";

/// "Reconnecting… 2 of 3 · Claude Code".
fn agent_pill_text(a: &AgentReconnect) -> String {
    format!("Reconnecting… {} of {} · {}", a.attempt, a.of, a.agent)
}

/// "Attempt 2 of 3. Shop Bad wasn’t answering. Why: “…”."
fn agent_strip_text(a: &AgentReconnect, name: &str) -> String {
    let why = a.why.trim();
    if why.is_empty() {
        format!("Attempt {} of {}. {name} wasn’t answering.", a.attempt, a.of)
    } else {
        format!("Attempt {} of {}. {name} wasn’t answering. Why: “{why}”.", a.attempt, a.of)
    }
}

/// "Connected 16:44 · own connection, pid 41822."
fn connected_text(at: &str, pid: Option<&str>) -> String {
    match pid {
        Some(p) => format!("Connected {at} · own connection, pid {p}."),
        None => format!("Connected {at} · own connection."),
    }
}

/// Why ↵ didn't run while a statement runs here (QA Run 12 continued,
/// item 5): `who` is the agent running it, if it is an agent's.
pub(crate) fn busy_text(who: Option<&str>) -> String {
    match who {
        Some(agent) => format!("Not run: {agent} is running a statement here. ↵ once it ends runs yours; Esc stops it."),
        None => "Not run: a statement is still running here. ↵ once it ends runs this; Esc stops it.".to_string(),
    }
}

/// The open the user stopped with Esc (QA Run 12, item 4).
pub(crate) fn stopped_text(name: &str) -> String {
    format!("{STOPPED_LEAD} pressed Esc before {name} connected. Nothing was sent; Try again opens it.")
}

/// The open the user cancelled from the connection header.
fn cancelled_text(name: &str) -> String {
    format!("{CANCELLED_LEAD} before {name} connected. Nothing was sent; Connect opens it.")
}

/// Why ↵ didn't run while not connected.
fn not_run_note(kind: Offline, name: &str) -> String {
    match kind {
        Offline::PasswordRefused => "Not run: not connected (password refused). Enter password… or Try again, then ↵ runs it.".to_string(),
        Offline::NotAnswering => format!("Not run: not connected ({name} isn’t answering). Try again, then ↵ runs it."),
        Offline::Other => "Not run: not connected. Try again, then ↵ runs it.".to_string(),
        Offline::SessionLost => format!("Not run: the session to {name} was lost. Reconnect, then ↵ runs it."),
    }
}

/// The live prompt's placeholder in a narrow terminal.
const NARROW_PLACEHOLDER: &str = "Type SQL";

/// The placeholder for the prompt's state (None: the engine's usual one;
/// Retrying names the connection, so its text is made by the caller).
fn placeholder_for(state: &PromptMode) -> Option<&'static str> {
    match state {
        PromptMode::Live => None,
        PromptMode::Held => Some("Choose Connect to open its own connection"),
        PromptMode::Down(Offline::PasswordRefused) => Some("Enter the password, or Try again, to run SQL"),
        PromptMode::Down(Offline::SessionLost) => Some("Reconnect to run SQL"),
        PromptMode::Down(_) => Some("Try again to run SQL"),
        PromptMode::Retrying => Some("Opening…"),
        PromptMode::Agent(_) => Some("Stop ends its attempts; then Try again is yours"),
    }
}

/// The opening lines' failure: "Couldn't open its connection: …", then the
/// server's own lines (FATAL 28P01 …), each on a line of its own.
pub(super) fn open_error_lines(e: &str) -> Vec<String> {
    let mut lines = e.lines().map(str::trim).filter(|l| !l.is_empty());
    let first = lines.next().unwrap_or("");
    // An open the user stopped (Esc) says so on its own: it didn't fail.
    let lead = if first.starts_with(STOPPED_LEAD) { first.to_string() } else { format!("Couldn’t open its connection: {first}") };
    std::iter::once(lead).chain(lines.map(str::to_string)).collect()
}

/// `message`, and for an SSH host that shows another key than the recorded
/// one, both keys and where the record stands, a line each: what the person
/// compares before they remove it.
fn with_changed_key(message: String, changed: Option<jnana_db::SshChangedKey>) -> String {
    // One connected to once is in no file, and its message has both keys.
    let recorded = changed.filter(|c| !c.file.as_os_str().is_empty());
    let Some(changed) = recorded.filter(|_| message.contains("host key of") && message.contains("changed")) else { return message };
    format!(
        "{message}\nRecorded key ({}, line {}): {}\nKey it showed now: {}",
        changed.file.display(),
        changed.line,
        changed.recorded,
        changed.shown
    )
}

/// How the line of an open the user stopped starts ([`stopped_text`], Esc;
/// [`cancelled_text`], Cancel).
const STOPPED_LEAD: &str = "Stopped: you";
const CANCELLED_LEAD: &str = "Stopped: you cancelled";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_open_stopped_with_esc_says_only_that() {
        assert_eq!(open_error_lines(&stopped_text("Hang")), vec!["Stopped: you pressed Esc before Hang connected. Nothing was sent; Try again opens it.".to_string()]);
    }

    #[test]
    fn failures_read_as_the_sidebar_says_them() {
        assert_eq!(Offline::of("Rejected for user postgres.\nFATAL 28P01: password authentication failed for user \"postgres\""), Offline::PasswordRefused);
        assert_eq!(Offline::of("error connecting to server: Connection refused (os error 61)"), Offline::NotAnswering);
        assert_eq!(Offline::of("database \"nope\" does not exist"), Offline::Other);
        assert_eq!(Offline::PasswordRefused.words(), "Password refused");
        assert_eq!(Offline::NotAnswering.words(), "Not answering");
    }

    #[test]
    fn a_failed_open_keeps_the_server_s_lines_apart() {
        let e = "Rejected for user postgres. Check the password.\nFATAL 28P01: password authentication failed for user \"postgres\"";
        assert_eq!(
            open_error_lines(e),
            vec!["Couldn’t open its connection: Rejected for user postgres. Check the password.".to_string(), "FATAL 28P01: password authentication failed for user \"postgres\"".to_string()]
        );
    }

    #[test]
    fn the_prompt_says_what_fixes_it() {
        assert_eq!(placeholder_for(&PromptMode::Down(Offline::PasswordRefused)), Some("Enter the password, or Try again, to run SQL"));
        assert_eq!(placeholder_for(&PromptMode::Down(Offline::NotAnswering)), Some("Try again to run SQL"));
        assert_eq!(placeholder_for(&PromptMode::Down(Offline::SessionLost)), Some("Reconnect to run SQL"));
        assert_eq!(placeholder_for(&PromptMode::Held), Some("Choose Connect to open its own connection"));
        assert_eq!(placeholder_for(&PromptMode::Live), None);
        let a = AgentReconnect { agent: "Claude Code".into(), attempt: 2, of: 3, why: "check the orders count again after the restart".into() };
        assert_eq!(placeholder_for(&PromptMode::Agent(a.clone())), Some("Stop ends its attempts; then Try again is yours"));
        assert_eq!(agent_pill_text(&a), "Reconnecting… 2 of 3 · Claude Code");
        assert_eq!(agent_strip_text(&a, "Shop Bad"), "Attempt 2 of 3. Shop Bad wasn’t answering. Why: “check the orders count again after the restart”.");
        assert_eq!(connected_text("16:44", Some("41822")), "Connected 16:44 · own connection, pid 41822.");
    }

    #[test]
    fn enter_with_sql_while_not_connected_says_why() {
        assert_eq!(not_run_note(Offline::PasswordRefused, "Shop Bad"), "Not run: not connected (password refused). Enter password… or Try again, then ↵ runs it.");
        assert_eq!(not_run_note(Offline::NotAnswering, "Shop Bad"), "Not run: not connected (Shop Bad isn’t answering). Try again, then ↵ runs it.");
        assert_eq!(not_run_note(Offline::SessionLost, "Shop"), "Not run: the session to Shop was lost. Reconnect, then ↵ runs it.");
    }
}
