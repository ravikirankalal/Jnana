//! Agent work in query, file and table tabs (phase 17, part 17l; canvas
//! page "Query, table and file tabs", cases F1 to F9 and T1 to T7):
//!
//! - **An untitled tab held by an agent** (`open_file` with no path, F9):
//!   "Query N", empty, on the agent's connection. No file is made on its
//!   own: it saves only where `save_file` says ([`QueryTab::save_as`]).
//! - **A table tab held by an agent** (`open_table`, T1): the tab the
//!   sidebar opens, with the agent's strip; its rows and columns once the
//!   table query has shown them.
//! - **The delete card** (`delete_file`, F7): "RaviBot wants to delete
//!   reports/old_totals.sql", Don't delete and Delete; no key and no focus
//!   until the user puts it on the card (then Esc is Don't delete). It
//!   asks like a write; Always allow never covers it (the app never
//!   answers it). Delete moves the file to the system Trash.
//! - **A code run's step on the strip**: "Code run c20, step 3: …" with the
//!   run's chip and Stop code run.
//!
//! The app (the agent tools) opens the tabs, holds them for the agent and
//! answers the tools; the tab shows what happens and reports the user's
//! answer.

use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, FocusHandle, Focusable as _, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, Styled as _, Window, div, rems,
};
use jnana_ui::Tone;
use uuid::Uuid;

use super::{QueryTab, QueryTabEvent, TableTarget};

/// The strip's words while an agent works in a tab it opened.
pub(crate) const FILE_STRIP: &str = jnana_ui::system_keys("is working in this tab with you. Its edits are undone with ⌘Z.", "is working in this tab with you. Its edits are undone with Ctrl+Z.");
pub(crate) const TABLE_STRIP: &str = "is working in this table. You can filter, sort and edit too.";

/// How recent the user's last change must be, with the editor focused, to
/// count as typing (a delete is then refused, nothing asked).
const TYPING: Duration = Duration::from_secs(5);

/// A code run's step, for the agent's strip (17l).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeRunStep {
    /// The run's id as the user reads it ("c20").
    pub run: String,
    /// The step of the run (1-based).
    pub step: u32,
    /// The run's chip, kept current by the app ("3 steps · 6 s"); `None`
    /// shows none.
    pub chip: Option<String>,
}

/// The strip's text during a code run's step: "Code run c20, step 3: is
/// running this file. Results show below, and what didn't run shows in the
/// tab's Activity." The sentence itself is the agent tool's
/// (`run_file`'s step text): the strip and the agent say one thing.
pub(crate) fn code_run_text(run: &CodeRunStep, text: &str) -> String {
    format!("Code run {}, step {}: {text}", run.run, run.step)
}

/// The run's chip on the strip's second row: its live RunMark, then "3
/// steps · 6 s" (canvas F5, T2).
pub(crate) fn run_chip(text: String, tone: Tone, cx: &App) -> AnyElement {
    let theme = cx.theme();
    h_flex()
        .id("query-agent-run-chip")
        .test_support()
        .min_w_0()
        .gap(rems(0.4))
        .items_center()
        .text_size(rems(0.8))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.muted_foreground)
        .child(jnana_ui::RunMark::new("query-agent-run-mark", tone))
        .child(div().min_w_0().truncate().child(SharedString::from(text)))
        .into_any_element()
}

/// A table tab an agent opened, once its rows show: what `open_table`
/// answers (with the app's step and handle).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentTableOpened {
    /// "public.orders" (the name alone without a schema).
    pub table: String,
    /// Rows the tab shows (the table query's limit caps them).
    pub rows: usize,
    /// The server had more rows than the limit fetched.
    pub truncated: bool,
    pub columns: Vec<String>,
}

/// How the delete card was answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeleteAnswer {
    /// The user chose Delete and the file is in the Trash.
    Deleted,
    /// The user chose Don't delete (or Esc).
    Declined,
    /// The card closed unanswered (the app took it back: the agent stopped,
    /// left or was released).
    NoAnswer,
    /// The user chose Delete, but the move to the Trash failed; the file
    /// is where it was.
    Failed(String),
    /// The user chose Delete, but the file is no longer as the card was
    /// asked about it (why), so nothing was deleted.
    Kept(&'static str),
}

impl DeleteAnswer {
    /// The answer's status word: "deleted", "declined", "no_answer",
    /// "failed".
    pub fn status(&self) -> &'static str {
        match self {
            DeleteAnswer::Deleted => "deleted",
            DeleteAnswer::Declined => "declined",
            DeleteAnswer::NoAnswer => "no_answer",
            DeleteAnswer::Failed(_) => "failed",
            DeleteAnswer::Kept(_) => "not_run",
        }
    }

    /// The answer in words, wherever it is shown: "Deleted", "Declined",
    /// "No answer", "Failed" (the status word is for the agent).
    pub fn words(&self) -> &'static str {
        match self {
            DeleteAnswer::Deleted => "Deleted",
            DeleteAnswer::Declined => "Declined",
            DeleteAnswer::NoAnswer => "No answer",
            DeleteAnswer::Failed(_) => "Failed",
            DeleteAnswer::Kept(_) => "Not deleted",
        }
    }

    /// What the strip says once the card closed (the question gone):
    /// "Not deleted: the agent's step ended before you answered".
    pub fn strip_text(&self) -> String {
        match self {
            DeleteAnswer::Deleted => "Deleted: the file is in the Trash; you can put it back from there.".into(),
            DeleteAnswer::Declined => "Not deleted: you chose Don’t delete.".into(),
            DeleteAnswer::NoAnswer => "Not deleted: the agent’s step ended before you answered.".into(),
            DeleteAnswer::Failed(why) => format!("Not deleted: moving it to the Trash failed ({why})."),
            DeleteAnswer::Kept(why) => format!("Not deleted: {why}."),
        }
    }
}

/// A code run's time so far, in whole units: "56 s", "2 min 5 s", "1 h 3 min".
pub(crate) fn elapsed_words(d: Duration) -> String {
    let s = d.as_secs();
    match s {
        0..60 => format!("{s} s"),
        60..3600 if s % 60 == 0 => format!("{} min", s / 60),
        60..3600 => format!("{} min {} s", s / 60, s % 60),
        _ => format!("{} h {} min", s / 3600, (s % 3600) / 60),
    }
}

/// The strip's second row text (canvas F5, T2): "4 steps · 56 s", the
/// chip's step count with the run's live time when its start is known,
/// else the chip as the app gave it.
pub(crate) fn run_chip_text(chip: Option<&str>, started: Option<std::time::Instant>) -> Option<String> {
    let steps = chip.map(|c| c.split(" · ").next().unwrap_or(c).to_string());
    match (steps, started) {
        (Some(steps), Some(at)) => Some(format!("{steps} · {}", elapsed_words(at.elapsed()))),
        (None, Some(at)) => Some(elapsed_words(at.elapsed())),
        (Some(_), None) => chip.map(str::to_string),
        (None, None) => None,
    }
}

/// Why a delete was refused without asking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeleteRefusal {
    /// The file has unsaved changes.
    UnsavedChanges,
    /// The user is typing in it.
    UserTyping,
    /// The tab has no file to delete (untitled, or already trashed).
    NoFile,
    /// A delete card is already open in this tab.
    AlreadyAsking,
}

impl DeleteRefusal {
    /// The error code the agent gets.
    pub fn code(self) -> &'static str {
        match self {
            DeleteRefusal::UnsavedChanges | DeleteRefusal::UserTyping => "unsaved_changes",
            DeleteRefusal::NoFile => "no_file",
            DeleteRefusal::AlreadyAsking => "already_asking",
        }
    }

    /// The message, in plain words.
    pub fn message(self) -> &'static str {
        match self {
            DeleteRefusal::UnsavedChanges => "the file has unsaved changes; nothing was asked",
            DeleteRefusal::UserTyping => "the user is typing in this file; nothing was asked",
            DeleteRefusal::NoFile => "this tab has no file on disk to delete",
            DeleteRefusal::AlreadyAsking => "this tab already asks the user to delete its file",
        }
    }
}

type OnAnswer = Box<dyn FnOnce(DeleteAnswer, &mut App)>;

/// The delete card while it waits.
pub(crate) struct DeleteAsk {
    agent: String,
    /// The path as the user reads it ("reports/old_totals.sql").
    shown: String,
    reason: String,
    path: PathBuf,
    focus: FocusHandle,
    /// The card itself: its keys work only with the keyboard on it.
    card: jnana_ui::CardKeys,
    /// Delete was chosen; the move to the Trash is under way.
    deleting: bool,
    on_answer: Option<OnAnswer>,
}

impl QueryTab {
    /// A new untitled query tab on `connection`, opened by `agent`
    /// (`open_file` with no path): "Query N", empty, with the agent's
    /// strip. No file is made on its own, not even by a first edit; it is
    /// saved only with a path ([`Self::save_as`]), until then ⌘S asks where.
    pub fn new_agent_untitled(connection: Uuid, agent: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self::new(Some(connection), String::new(), false, window, cx);
        this.agent_untitled = true;
        this.set_agent_strip(Some((agent, None, FILE_STRIP)), cx);
        this
    }

    /// Whether this is an agent's untitled tab that was never saved.
    pub fn is_agent_untitled(&self) -> bool {
        self.agent_untitled && self.file.is_none()
    }

    /// The text's lines as an agent counts them: 0 for an empty tab.
    pub fn line_count(&self, cx: &App) -> usize {
        self.sql(cx).lines().count()
    }

    /// `schema.name`'s table tab on `connection`, opened by `agent`
    /// (`open_table`): the tab the sidebar opens (its table query runs at
    /// once), with the agent's strip. Its rows: [`Self::agent_table_opened`]
    /// once [`QueryTabEvent::RunningChanged`] says the query ended.
    pub fn new_agent_table(connection: Uuid, target: TableTarget, agent: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self::new_table(connection, target, window, cx);
        this.set_agent_strip(Some((agent, None, TABLE_STRIP)), cx);
        this
    }

    /// A table tab's table, rows shown and columns, once the grid shows its
    /// table query's rows; `None` before (still running, or the grid shows
    /// another statement's rows) and in a regular tab.
    pub fn agent_table_opened(&self, cx: &App) -> Option<AgentTableOpened> {
        let target = self.table_target()?;
        let controls = self.results_ui.read(cx);
        if !controls.agent_ready() {
            return None;
        }
        // Not opened until its rows are all in: a count part-way isn't one.
        let rows = controls.agent_rows(0, cx).filter(|r| !r.still_loading)?;
        let table = if target.schema().is_empty() { target.name().to_string() } else { format!("{}.{}", target.schema(), target.name()) };
        Some(AgentTableOpened { table, rows: rows.shown, truncated: rows.truncated, columns: rows.columns })
    }

    /// Shows (or clears) the code run's step on the agent's strip: "Code
    /// run c20, step 3: …", its chip and Stop code run. The app sets it
    /// when a run's step acts in this tab and clears it after.
    pub fn set_code_run_step(&mut self, step: Option<CodeRunStep>, cx: &mut Context<Self>) {
        // Another run (or none): the old run's start no longer applies.
        if step.as_ref().map(|s| &s.run) != self.code_run.as_ref().map(|s| &s.run) {
            self.code_run_started = None;
            self.code_run_tick = None;
            self.code_run_waiting = false;
        }
        // The run ended: the Step chip keeps its last step (not the
        // session's counter) until the agent's next step in this tab.
        match (&self.code_run, &step) {
            (Some(old), None) => self.last_run_step = Some(old.step),
            (_, Some(_)) => self.last_run_step = None,
            _ => {}
        }
        if self.code_run != step {
            self.code_run = step;
            cx.notify();
        }
    }

    /// The step the strip's Step chip names: the code run's while one acts
    /// here, else the last run's until the agent's next step, else the
    /// session's step.
    pub fn strip_step_label(&self) -> Option<u32> {
        let session = self.agent_strip.as_ref()?.step?;
        Some(self.code_run.as_ref().map(|r| r.step).or(self.last_run_step).unwrap_or(session))
    }

    /// Whether the code run on the strip waits for the user now, wherever
    /// it asks (a delete card in another tab, a dialog): its second row then
    /// reads "Waiting for your OK: <reason>" in every tab of the run. A
    /// delete card in this tab counts without it. Cleared with the run.
    pub fn set_code_run_waiting(&mut self, waiting: bool, cx: &mut Context<Self>) {
        if self.code_run.is_some() && self.code_run_waiting != waiting {
            self.code_run_waiting = waiting;
            cx.notify();
        }
    }

    /// The words before the run's reason on the strip's second row.
    pub fn code_run_state(&self) -> Option<&'static str> {
        self.code_run.as_ref()?;
        Some(if self.code_run_waiting || self.delete_ask.is_some() { "Waiting for your OK" } else { "Running code" })
    }

    /// When the code run on the strip began, so its second row reads "4
    /// steps · 56 s" and counts on each second while the run shows. The
    /// app sets it with the step ([`Self::set_code_run_step`] first);
    /// cleared with the run.
    pub fn set_code_run_started(&mut self, started: Option<std::time::Instant>, cx: &mut Context<Self>) {
        if self.code_run.is_none() || self.code_run_started == started {
            return;
        }
        self.code_run_started = started;
        self.code_run_tick = started.map(|_| {
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    let live = this.update(cx, |t, cx| {
                        cx.notify();
                        t.code_run.is_some()
                    });
                    if !matches!(live, Ok(true)) {
                        break;
                    }
                }
            })
        });
        cx.notify();
    }

    /// Who the tab's next runs are for (17f, 17i): the agent's client and
    /// registered name, its reason, and the code run and step. Activity and
    /// History rows of those runs carry it. The app sets it before an
    /// agent's step in this tab and clears it (`None`) after.
    pub fn set_agent_note(&mut self, note: Option<jnana_db::AgentNote>) {
        self.agent_note = note;
    }

    /// Whether an agent's step here already said who it is.
    pub fn has_agent_note(&self) -> bool {
        self.agent_note.is_some()
    }

    /// An agent's call may run the table query (opening the table, loading
    /// its rows, connecting): that run carries it into Activity.
    pub fn set_agent_table_run(&mut self, note: jnana_db::AgentNote) {
        self.agent_table_run = Some(note);
        self.table_run_yours = false;
    }

    /// The call ended: with no run of the tab's on its way, the next table
    /// query is the user's again.
    pub fn end_agent_table_run(&mut self) {
        if self.running.is_none() && self.waiting.is_none() && !self.table_run_queued && !self.run_when_shown {
            self.agent_table_run = None;
        }
    }

    /// Takes who the table query starting now is for.
    pub(super) fn take_table_run_agent(&mut self) -> Option<jnana_db::AgentNote> {
        // A load you asked for is yours, whatever step of an agent's is here.
        let agent = if self.table_run_yours { None } else { self.agent_note.clone().or_else(|| self.agent_table_run.take()) };
        #[cfg(any(test, feature = "test-support"))]
        self.table_run_agents.push(agent.clone());
        agent
    }

    /// Who each table query this tab ran was for, oldest first.
    #[cfg(any(test, feature = "test-support"))]
    pub fn table_run_agents(&self) -> &[Option<jnana_db::AgentNote>] {
        &self.table_run_agents
    }

    /// The note the tab's runs carry now.
    pub fn agent_note(&self) -> Option<&jnana_db::AgentNote> {
        self.agent_note.as_ref()
    }

    /// The code run step the strip names.
    pub fn code_run_step(&self) -> Option<&CodeRunStep> {
        self.code_run.as_ref()
    }

    /// Takes the agent's tint off the lines it changed: a save, or the
    /// app when the agent releases the file.
    pub fn clear_agent_tint(&mut self, cx: &mut Context<Self>) {
        if self.agent_text.take().is_some() || !self.agent_range.get_ranges(cx).is_empty() {
            self.agent_range.clear(cx);
            cx.notify();
        }
    }

    /// The 2 px Agent bar beside the lines the agent changed, down the
    /// gutter's left edge, as long as their tint lasts (canvas F2, F3: who
    /// changed them). Drawn over the editor like the statement badges.
    pub(super) fn render_agent_bars(&self, cx: &App) -> Option<AnyElement> {
        let ranges = self.agent_range.get_ranges(cx);
        if ranges.is_empty() {
            return None;
        }
        let editor = self.editor.clone();
        let color = Tone::Agent.fg(cx);
        // The changed lines' tint spans the whole line (the editor's own
        // range fill covers the text only), at tint strength so it reads
        // in light too.
        let tint = Tone::Agent.tint(cx);
        Some(
            gpui_kit::canvas(
                move |bounds, _, cx| {
                    let state = editor.read(cx);
                    let x = state.input_bounds().origin.x;
                    let right = bounds.origin.x + bounds.size.width;
                    ranges
                        .iter()
                        .filter_map(|r| {
                            let top = state.range_to_bounds(&(r.start..r.start))?;
                            // The last character's line, not the line after
                            // the range's final line break.
                            let last = r.end.saturating_sub(1).max(r.start);
                            let bottom = state.range_to_bounds(&(last..last))?;
                            let (y0, y1) = (top.origin.y, bottom.origin.y + bottom.size.height);
                            let bar = gpui_kit::Bounds::from_corners(gpui_kit::point(x, y0), gpui_kit::point(x + gpui_kit::px(2.), y1));
                            let row = gpui_kit::Bounds::from_corners(gpui_kit::point(x + gpui_kit::px(2.), y0), gpui_kit::point(right, y1));
                            Some((bar, row))
                        })
                        .collect::<Vec<_>>()
                },
                move |bounds, bars, window, _| {
                    window.with_content_mask(Some(gpui_kit::ContentMask { bounds }), |window| {
                        for (bar, row) in bars {
                            window.paint_quad(gpui_kit::fill(row, tint));
                            window.paint_quad(gpui_kit::fill(bar, color));
                        }
                    });
                },
            )
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .into_any_element(),
        )
    }

    /// Whether Esc now answers the delete card (Don't delete): only with
    /// the keyboard on the card. An Esc from the editor, a popover or any
    /// other overlay was meant for that.
    pub(super) fn delete_esc_answers(&self, window: &Window, cx: &App) -> bool {
        self.delete_ask.as_ref().is_some_and(|ask| ask.card.has_focus(window, cx) || ask.focus.is_focused(window))
    }

    /// The agent was renamed: an open delete card asks in its new name
    /// ("OpsBot wants to delete …"). Whether a card took it. The tab's
    /// cards are its own agent's, so the card follows that agent's rename.
    pub(super) fn rename_delete_ask(&mut self, name: &str) -> bool {
        match self.delete_ask.as_mut() {
            Some(ask) if ask.agent != name => {
                ask.agent = name.to_string();
                true
            }
            _ => false,
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn delete_esc_answers_for_test(&self, window: &Window, cx: &App) -> bool {
        self.delete_esc_answers(window, cx)
    }

    /// Gives the open delete card's Don't delete the keyboard.
    #[cfg(any(test, feature = "test-support"))]
    pub fn focus_delete_card_for_test(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ask) = &self.delete_ask {
            ask.focus.focus(window, cx);
        }
    }

    /// Whether the user is typing in the tab: the editor has the keyboard
    /// and the user changed the text in the last few seconds.
    pub fn user_typing(&self, window: &Window, cx: &App) -> bool {
        self.editor.focus_handle(cx).is_focused(window) && self.last_user_edit.is_some_and(|at| at.elapsed() < TYPING)
    }

    /// Asks the user, in this tab, whether `agent` may delete its file
    /// (`delete_file`): the card "RaviBot wants to delete
    /// reports/old_totals.sql" (`shown`: the path as the user reads it),
    /// the agent's `reason`, Don't delete and Delete. The card takes no
    /// key and moves no focus until the user puts it there (a click, or Tab).
    /// Refused, nothing asked, when the file has unsaved changes or the
    /// user is typing in it. `on_answer` gets the answer once (never for
    /// a tab closed while it asks: the app counts that as no answer);
    /// [`QueryTabEvent::DeleteAnswered`] says it too.
    pub fn ask_delete(
        &mut self,
        agent: &str,
        shown: &str,
        reason: &str,
        on_answer: impl FnOnce(DeleteAnswer, &mut App) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), DeleteRefusal> {
        if self.delete_ask.is_some() {
            return Err(DeleteRefusal::AlreadyAsking);
        }
        let path = self.file_path().map(std::path::Path::to_path_buf).filter(|p| p.exists()).ok_or(DeleteRefusal::NoFile)?;
        if self.is_unsaved(cx) {
            return Err(DeleteRefusal::UnsavedChanges);
        }
        if self.user_typing(window, cx) {
            return Err(DeleteRefusal::UserTyping);
        }
        let focus = cx.focus_handle();
        self.delete_ask = Some(DeleteAsk {
            agent: agent.to_string(),
            shown: shown.to_string(),
            reason: reason.to_string(),
            path,
            focus,
            card: jnana_ui::CardKeys::new(cx),
            deleting: false,
            on_answer: Some(Box::new(on_answer)),
        });
        cx.emit(QueryTabEvent::DeleteAsked);
        cx.notify();
        Ok(())
    }

    /// The agent whose delete card waits in this tab (Needs you counts it).
    pub fn delete_asking(&self) -> Option<&str> {
        self.delete_ask.as_ref().map(|a| a.agent.as_str())
    }

    /// Closes the delete card unanswered (the agent stopped, left or was
    /// released): the answer is `no_answer`. Not while the Trash move is
    /// under way (the user already chose).
    pub fn cancel_delete_ask(&mut self, cx: &mut Context<Self>) {
        if self.delete_ask.as_ref().is_some_and(|a| !a.deleting) {
            jnana_connections::acts::unanswered(cx.entity_id(), cx);
            self.finish_delete(DeleteAnswer::NoAnswer, cx);
        }
    }

    /// The user's answer on the card: Delete (`true`) moves the file to the
    /// Trash, then answers; Don't delete answers at once.
    pub fn answer_delete(&mut self, delete: bool, cx: &mut Context<Self>) {
        let Some(asked) = self.delete_ask.as_ref().filter(|a| !a.deleting).map(|a| a.path.clone()) else { return };
        let answered = if delete { jnana_connections::acts::Did::Allowed } else { jnana_connections::acts::Did::Denied };
        jnana_connections::acts::by_user(cx.entity_id(), answered, cx);
        if !delete {
            self.finish_delete(DeleteAnswer::Declined, cx);
            return;
        }
        // Delete is for the file the card named, as it was when asked: not
        // one moved or renamed since, nor over text typed meanwhile.
        if self.file_path() != Some(asked.as_path()) {
            self.finish_delete(DeleteAnswer::Kept("the file was moved or renamed while the card waited"), cx);
            return;
        }
        if self.is_unsaved(cx) {
            self.finish_delete(DeleteAnswer::Kept("the file changed while the card waited and isn’t saved yet"), cx);
            return;
        }
        let Some(ask) = self.delete_ask.as_mut() else { return };
        ask.deleting = true;
        let path = ask.path.clone();
        cx.notify();
        let job = cx.background_spawn({
            let path = path.clone();
            async move { jnana_scripts::removing(&path, || trash::delete(&path)).map_err(|e| e.to_string()) }
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            _ = this.update(cx, |this, cx| match result {
                Ok(()) => {
                    cx.emit(QueryTabEvent::FileTrashed(path));
                    this.finish_delete(DeleteAnswer::Deleted, cx);
                }
                Err(e) => this.finish_delete(DeleteAnswer::Failed(format!("Couldn’t move it to the Trash: {e}")), cx),
            });
        })
        .detach();
    }

    fn finish_delete(&mut self, answer: DeleteAnswer, cx: &mut Context<Self>) {
        let Some(mut ask) = self.delete_ask.take() else { return };
        // The strip still asks "Delete or Don't delete": until the app says
        // something else there, it says what happened instead.
        self.delete_ended = self.agent_strip.as_ref().map(|s| (s.text.clone(), answer.strip_text()));
        if let Some(on_answer) = ask.on_answer.take() {
            on_answer(answer.clone(), cx);
        }
        cx.emit(QueryTabEvent::DeleteAnswered(answer));
        cx.notify();
    }

    /// The delete card under the strip: Warning faint with its line, as a
    /// write's card waits (canvas F7).
    pub(super) fn render_delete_card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ask = self.delete_ask.as_ref()?;
        let warning = Tone::Warning;
        let (line, faint) = (warning.line(cx), warning.faint(cx));
        let theme = cx.theme();
        let text_line = |id: &'static str, text: String| {
            div().id(id).test_support().text_size(rems(0.8)).text_color(theme.foreground).child(SharedString::from(text))
        };
        let deleting = ask.deleting;
        // Changed on disk since it asked: Delete would choose for the user.
        let held = self.changed_on_disk();
        let reason = (!ask.reason.trim().is_empty()).then(|| text_line("query-delete-why", format!("Why: {}", ask.reason.trim())));
        Some(
            ask.card
                .hold(v_flex(), |_, _, _| {})
                .id("query-delete-card")
                .test_support()
                .flex_none()
                .mx_3()
                .my_1p5()
                .px(rems(0.8))
                .py(rems(0.6667))
                .gap(rems(0.4))
                .rounded(theme.radius_lg)
                .border_1()
                .border_color(line)
                .bg(faint)
                .text_color(theme.foreground)
                .child(
                    div()
                        .id("query-delete-title")
                        .test_support()
                        .text_size(rems(0.8667))
                        .font_weight(FontWeight::MEDIUM)
                        .child(SharedString::from(format!("{} wants to delete {}", ask.agent, ask.shown))),
                )
                .child(text_line(
                    "query-delete-trash",
                    if deleting { "Moving it to the Trash…".to_string() } else { "It moves to the Trash; you can put it back from there".to_string() },
                ))
                .children(held.then(|| text_line("query-delete-held", "It changed on disk and this tab has edits that aren’t saved: choose Reload or Keep mine before deleting it.".to_string())))
                .children(reason)
                .child(
                    h_flex()
                        .justify_end()
                        .gap_2()
                        .pt(rems(0.1333))
                        .child(
                            Button::new("query-delete-decline")
                                .outline()
                                .small()
                                .label("Don’t delete")
                                .track_focus(&ask.focus)
                                .disabled(deleting)
                                .on_click(cx.listener(|this, _, _, cx| this.answer_delete(false, cx))),
                        )
                        .child(
                            Button::new("query-delete-confirm")
                                .danger()
                                .small()
                                .label("Delete")
                                .disabled(deleting || held)
                                .on_click(cx.listener(|this, _, _, cx| this.answer_delete(true, cx))),
                        ),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{CodeRunStep, DeleteAnswer, DeleteRefusal, code_run_text};

    #[test]
    fn the_strip_names_the_run_and_its_step() {
        let run = CodeRunStep { run: "c20".into(), step: 3, chip: Some("3 steps · 6 s".into()) };
        assert_eq!(
            code_run_text(&run, "is running this file. Results show below, and what didn’t run shows in the tab’s Activity."),
            "Code run c20, step 3: is running this file. Results show below, and what didn’t run shows in the tab’s Activity."
        );
    }

    #[test]
    fn delete_answers_and_refusals_have_their_codes() {
        assert_eq!(DeleteAnswer::Deleted.status(), "deleted");
        assert_eq!(DeleteAnswer::Declined.status(), "declined");
        assert_eq!(DeleteAnswer::NoAnswer.status(), "no_answer");
        assert_eq!(DeleteAnswer::Failed("x".into()).status(), "failed");
        assert_eq!(DeleteRefusal::UnsavedChanges.code(), "unsaved_changes");
        assert_eq!(DeleteRefusal::UserTyping.code(), "unsaved_changes", "typing counts as unsaved changes");
        assert_eq!(DeleteRefusal::NoFile.code(), "no_file");
    }

    #[test]
    fn delete_answers_read_as_words() {
        assert_eq!(DeleteAnswer::Deleted.words(), "Deleted");
        assert_eq!(DeleteAnswer::Declined.words(), "Declined");
        assert_eq!(DeleteAnswer::NoAnswer.words(), "No answer");
        assert_eq!(DeleteAnswer::Failed("x".into()).words(), "Failed");
        assert!(DeleteAnswer::NoAnswer.strip_text().starts_with("Not deleted: "));
        assert!(!DeleteAnswer::NoAnswer.strip_text().contains("Delete or"));
    }

    #[test]
    fn the_runs_time_reads_in_whole_units() {
        use super::{elapsed_words, run_chip_text};
        use std::time::{Duration, Instant};
        assert_eq!(elapsed_words(Duration::from_secs(56)), "56 s");
        assert_eq!(elapsed_words(Duration::from_secs(120)), "2 min");
        assert_eq!(elapsed_words(Duration::from_secs(125)), "2 min 5 s");
        assert_eq!(elapsed_words(Duration::from_secs(3_780)), "1 h 3 min");
        assert_eq!(run_chip_text(Some("4 steps · 1 s"), None).as_deref(), Some("4 steps · 1 s"), "the app's chip as given");
        let started = Instant::now() - Duration::from_secs(56);
        assert_eq!(run_chip_text(Some("4 steps · 1 s"), Some(started)).as_deref(), Some("4 steps · 56 s"), "the live time");
        assert_eq!(run_chip_text(None, None), None);
    }
}
