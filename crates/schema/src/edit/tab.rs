//! `EditSchemaTab`: the tab of one table's draft for its whole life: what the
//! window makes, names, keeps over a restart, asks about before closing and
//! hears from.
//!
//! Not here: what the draft holds and what its changes are
//! (`jnana_db::alter`), the tab bar, the closing dialog and the session file
//! (`jnana`), reading, typing, applying and drawing (the sibling modules).

use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{AnyView, AppContext as _, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable, SharedString, Subscription, Window};
use jnana_connections::{ConnectionRegistry, ForeignKeys, RegistryEvent};
use jnana_db::alter::{AlterPlan, Draft, DraftLine, LineState, Problem};
use jnana_ui::system::{DraftShare, DraftWidths, PanelFilter};
use uuid::Uuid;

use super::apply::Applying;
use super::change::History;
use super::checks::Checks;
use super::grid::{self, At, Sheet, Tab};
use super::panel::RunsPanel;
use super::runs;
use super::read::Reading;
use super::server::{Live, Server};
use super::typing::Cursor;

/// What the tab asks or tells the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditSchemaEvent {
    /// What [`EditSchemaTab::draft_to_save`], the title or the count of
    /// changes give is different: the window keeps its session.
    DraftChanged,
    /// Something ran, or may have: what shows this table reads it again.
    /// `was`: its name before, empty for a table just created; the tab's
    /// [`EditSchemaTab::name`] is its name now.
    TableChanged { was: SharedString },
    /// This table's schema tab.
    ShowSchema,
    /// This table's table tab, filtered to the rows in the way when a
    /// condition is given.
    ShowRows { filter: Option<String> },
    /// "What runs" has something that has to be seen (a question, a run, a
    /// failure): a window that shows it in its panel opens the panel.
    ShowRuns,
}

/// Before a kept draft whose statements were on their way.
const UNFINISHED: &str = "unfinished:";

pub struct EditSchemaTab {
    /// The draft was kept while it was being applied, and the table has not
    /// been read since.
    pub(super) unfinished: bool,
    /// A new table's name that the server was found to have already.
    pub(super) taken: Option<String>,
    /// The lines of the statements a failed run got done, until the table has
    /// been read again.
    pub(super) ran: Vec<DraftLine>,
    /// The draft that was applied, until the table has been read again.
    pub(super) applied: Option<Draft>,
    /// A new table's name has been opened for typing once.
    pub(super) name_offered: bool,
    pub(super) connection: Uuid,
    pub(super) schema: SharedString,
    /// The table's name on the server; empty for one not created yet.
    pub(super) name: SharedString,
    pub(super) focus: FocusHandle,
    pub(super) server: Rc<dyn Server>,
    /// Drawn once: nothing is read before.
    pub(super) drawn: bool,
    pub(super) draft: Option<Draft>,
    pub(super) reading: Reading,
    pub(super) history: History,
    pub(super) cursor: Cursor,
    /// Each line's state; `None` until the draft was worked out.
    pub(super) states: Option<HashMap<DraftLine, LineState>>,
    /// The statements of the draft, or what stops them.
    pub(super) plan: Option<Result<AlterPlan, Vec<Problem>>>,
    pub(super) checks: Checks,
    pub(super) applying: Applying,
    pub(super) find: Entity<PanelFilter>,
    pub(super) search: Entity<InputState>,
    /// Which of the columns that match is shown.
    pub(super) found: usize,
    /// The column to select once the table is read.
    pub(super) wanted_column: Option<SharedString>,
    /// The tab of keys in front.
    pub(super) front: Tab,
    /// The columns' widths as the user made them: of the columns, then of
    /// each tab.
    pub(super) widths: [DraftWidths; 5],
    /// The size of the part under the columns, one for every such tab.
    pub(super) share: DraftShare,
    /// The window shows "What runs" for this tab now.
    pub(super) panel_shown: bool,
    runs_panel: Entity<RunsPanel>,
    _subscriptions: [Subscription; 4],
}

impl EventEmitter<EditSchemaEvent> for EditSchemaTab {}

impl Focusable for EditSchemaTab {
    fn focus_handle(&self, _: &gpui_kit::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EditSchemaTab {
    /// The tab of a table that exists. Nothing is read before it is drawn.
    pub fn new(connection: Uuid, schema: SharedString, name: SharedString, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::with_server(connection, schema, name, Rc::new(Live), window, cx)
    }

    /// The same page for a table to be created in `schema`.
    pub fn new_table(connection: Uuid, schema: SharedString, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::new(connection, schema, SharedString::default(), window, cx)
    }

    /// The tab over `server`; an empty `name` is a new table.
    pub(super) fn with_server(
        connection: Uuid,
        schema: SharedString,
        name: SharedString,
        server: Rc<dyn Server>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Find a column"));
        let find = cx.new(|cx| PanelFilter::new(search.clone(), window, cx));
        find.update(cx, |find, _| find.return_focus_to(focus.clone()));
        let registry = ConnectionRegistry::global(cx);
        let keys = ForeignKeys::global(cx);
        let subscriptions = [
            cx.observe(&keys, |this, _, cx| this.take_incoming(cx)),
            // Shown again: the rows may have changed meanwhile.
            cx.on_focus_in(&focus, window, |this, _, cx| this.check_again(cx)),
            cx.subscribe(&registry, |this, _, event, cx| {
                let RegistryEvent::StatusChanged(id) = event else { return };
                if *id == this.connection {
                    this.connection_changed(cx);
                }
            }),
            cx.subscribe(&search, |this, _, event: &InputEvent, cx| match event {
                InputEvent::Change => {
                    this.found = 0;
                    this.find_column(cx);
                }
                // Enter goes on to the next column that matches.
                InputEvent::PressEnter { .. } => {
                    this.found += 1;
                    this.find_column(cx);
                }
                _ => {}
            }),
        ];
        Self {
            unfinished: false,
            taken: None,
            ran: Vec::new(),
            applied: None,
            name_offered: false,
            connection,
            schema,
            name,
            focus,
            server,
            drawn: false,
            draft: None,
            reading: Reading::default(),
            history: History::default(),
            cursor: Cursor::default(),
            states: None,
            plan: None,
            checks: Checks::default(),
            applying: Applying::default(),
            find,
            search,
            found: 0,
            wanted_column: None,
            front: Tab::Foreign,
            widths: Default::default(),
            share: DraftShare::default(),
            panel_shown: false,
            runs_panel: {
                let me = cx.entity();
                cx.new(|cx| RunsPanel::new(&me, cx))
            },
            _subscriptions: subscriptions,
        }
    }

    /// Takes back the draft the session file kept, before the first draw. It
    /// is compared with the table when the tab is shown. Text this build
    /// can't read is dropped.
    pub fn set_kept_draft(&mut self, saved: &str, cx: &mut Context<Self>) {
        let unfinished = saved.strip_prefix(UNFINISHED);
        self.unfinished = unfinished.is_some();
        self.draft = Draft::from_saved(unfinished.unwrap_or(saved));
        // A field open on another draft holds nothing of this one.
        self.cursor.close();
        // Nothing worked out from another draft stands.
        self.states = None;
        self.plan = None;
        self.history.clear();
        // Already on the screen: it is compared now.
        if self.drawn {
            self.reading.done = false;
            self.read(cx);
        }
        cx.notify();
    }

    /// The draft for the session file, one line; `None` when there is nothing
    /// to keep. One taken while a run was unfinished says so, and is read and
    /// compared with the table before anything else.
    pub fn draft_to_save(&self) -> Option<String> {
        let saved = self.draft.as_ref().filter(|_| self.worth_keeping()).map(Draft::to_saved)?;
        Some(if self.unfinished || self.applying.run.is_some() { format!("{UNFINISHED}{saved}") } else { saved })
    }

    pub fn connection(&self) -> Uuid {
        self.connection
    }

    pub fn schema(&self) -> &SharedString {
        &self.schema
    }

    /// Empty for a table not created yet.
    pub fn name(&self) -> &SharedString {
        &self.name
    }

    pub fn is_new_table(&self) -> bool {
        self.name.is_empty()
    }

    /// "orders"; "New table" until a new table has a name.
    pub fn title(&self) -> SharedString {
        let typed = self.draft.as_ref().map(Draft::name).filter(|name| !name.is_empty());
        match (self.is_new_table(), typed) {
            (false, _) => self.name.clone(),
            (true, Some(name)) => name.to_string().into(),
            (true, None) => "New table".into(),
        }
    }

    /// "orders, edit schema".
    pub fn full_title(&self) -> SharedString {
        format!("{}, edit schema", self.title()).into()
    }

    /// How many lines of the table the draft changes. A key that goes with
    /// its column is that column's change.
    pub fn changes(&self) -> usize {
        // What ran is no longer waiting, read back or not.
        let Some(draft) = self.draft.as_ref().filter(|_| self.applied.is_none()) else { return 0 };
        // One count everywhere: the button's, where there is a plan.
        if let Some(Ok(plan)) = &self.plan {
            return super::words::users_changes(plan);
        }
        // A new table's lines are never "changed": touched and without a plan,
        // it still waits.
        if draft.is_new_table() {
            return usize::from(*draft != Draft::new_table(draft.base().clone()));
        }
        let goes_with_a_column = |line| match line {
            DraftLine::Key(id) => draft.key(id).is_some_and(|key| key.dropped_with.is_some()),
            _ => false,
        };
        let count = |lines: &mut dyn Iterator<Item = DraftLine>| lines.filter(|line| !goes_with_a_column(*line)).count();
        match &self.states {
            Some(states) => count(&mut states.iter().filter(|(_, state)| **state != LineState::Unchanged).map(|(line, _)| *line)),
            None => count(&mut draft.changed_lines().into_iter()),
        }
    }

    /// What will happen to `line`, as worked out at the draft's last change:
    /// asking the draft again for each line of each frame is slow on a wide
    /// table.
    pub(super) fn state(&self, line: DraftLine) -> LineState {
        // A line not named yet was worked out by no change; a new one is
        // cheap to ask about.
        let worked_out = self.states.as_ref().and_then(|states| states.get(&line)).copied();
        worked_out.or_else(|| self.draft.as_ref().map(|draft| draft.line_state(line))).unwrap_or(LineState::Unchanged)
    }

    /// Whether the draft holds something the user did.
    fn worth_keeping(&self) -> bool {
        self.draft.as_ref().filter(|_| self.applied.is_none()).is_some_and(|draft| {
            if draft.is_new_table() { *draft != Draft::new_table(draft.base().clone()) } else { self.changes() > 0 }
        })
    }

    /// Statements are on their way: the tab is not closed meanwhile.
    pub fn is_applying(&self) -> bool {
        self.applying.is_running()
    }

    /// Whether a failure or a Stop leaves the table as it was.
    pub fn all_or_nothing(&self) -> bool {
        match (self.applying.running_plan(), &self.reading.offer) {
            (Some(plan), _) => plan.all_or_nothing,
            (None, Some(offer)) => offer.all_or_nothing,
            (None, None) => false,
        }
    }

    /// What to ask before closing the tab; `None` when it closes at once.
    pub fn close_question(&self) -> Option<SharedString> {
        let draft = self.draft.as_ref().filter(|_| self.worth_keeping())?;
        if draft.is_new_table() {
            return Some("Discard the new table?".into());
        }
        Some(format!("Discard {} to {}?", super::words::counted(self.changes(), "change", "changes"), self.name).into())
    }

    /// One line for agents, which only see the tab.
    pub fn agent_line(&self) -> SharedString {
        let waiting = match self.changes() {
            _ if self.is_new_table() => "not created yet".to_string(),
            0 => "no changes waiting".to_string(),
            n => format!("{} waiting for the user", super::words::counted(n, "change", "changes")),
        };
        format!("{}, {waiting}", self.full_title()).into()
    }

    /// Opened from one of the table's columns: that line is selected.
    pub fn select_column(&mut self, column: SharedString, cx: &mut Context<Self>) {
        self.wanted_column = Some(column);
        self.go_to_wanted_column(cx);
    }

    /// What the tab brings for the window's panel at the right edge, and the
    /// panel's title. The panel's head is the window's.
    pub fn panel(&self) -> Option<(SharedString, AnyView)> {
        Some((runs::TITLE.into(), self.runs_panel.clone().into()))
    }

    /// How many statements the panel holds.
    pub fn statements(&self) -> usize {
        self.shown_plan().map_or(0, |plan| plan.steps.len())
    }

    /// Whether there is anything to copy.
    pub fn can_copy_sql(&self) -> bool {
        self.shown_plan().is_some_and(|plan| !plan.is_empty())
    }

    /// Puts the statements, as they are sent, on the clipboard.
    pub fn copy_sql(&mut self, cx: &mut Context<Self>) {
        if !self.keep(cx) {
            return;
        }
        if let Some(plan) = self.shown_plan().filter(|plan| !plan.is_empty()) {
            cx.write_to_clipboard(ClipboardItem::new_string(plan.script()));
        }
    }

    /// The window says whether "What runs" is in sight for this tab: ⌘↵ shows
    /// it first and sends only then.
    pub fn set_panel_shown(&mut self, shown: bool, cx: &mut Context<Self>) {
        if self.panel_shown == shown {
            return;
        }
        self.panel_shown = shown;
        if !shown {
            self.applying.guard_open = false;
        }
        cx.notify();
    }

    /// The window's one size of the part under the columns, for every such
    /// tab.
    pub fn set_split_share(&mut self, share: DraftShare, cx: &mut Context<Self>) {
        self.share = share;
        cx.notify();
    }

    /// The statements in sight: a run's, its report's, else the draft's.
    pub(super) fn shown_plan(&self) -> Option<&AlterPlan> {
        match (&self.applying.run, &self.applying.last) {
            (Some(run), _) => Some(&run.plan),
            (None, Some((plan, _))) => Some(plan),
            (None, None) => self.plan.as_ref().and_then(|plan| plan.as_ref().ok()),
        }
    }

    /// The window's Refresh: the table is read again and the draft put on it.
    /// Nothing for a tab never drawn, which reads when it is.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.drawn && !self.is_applying() {
            self.read(cx);
            self.check_again(cx);
        }
    }

    pub(super) fn go_to_wanted_column(&mut self, cx: &mut Context<Self>) {
        let (Some(draft), Some(wanted)) = (&self.draft, &self.wanted_column) else { return };
        if !self.reading.done {
            return;
        }
        let wanted: &str = wanted;
        if let Some(row) = draft.columns().iter().position(|column| column.value.name == wanted) {
            self.cursor.at = At { sheet: Sheet::Columns, row, cell: grid::NAME };
        }
        self.wanted_column = None;
        cx.notify();
    }

    /// A test's stand-in for a run on its way, for the window's tests.
    #[cfg(feature = "test-support")]
    pub fn simulate_applying(&mut self, cx: &mut Context<Self>) {
        self.applying.pretend = true;
        cx.notify();
    }

    /// The simulated run ends.
    #[cfg(feature = "test-support")]
    pub fn simulate_report(&mut self, cx: &mut Context<Self>) {
        self.applying.pretend = false;
        cx.emit(EditSchemaEvent::DraftChanged);
        cx.notify();
    }
}
