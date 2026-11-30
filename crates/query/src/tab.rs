//! A query tab: the SQL editor over the output (results grid, messages,
//! activity), running statements on the tab's connection.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::base::SelectableText;
use gpui_kit::component::clipboard::Clipboard;
use gpui_kit::component::input::{Editor, EditorState, InputEvent, RangeDecoration, RangeDecorationCollection, RangeDecorationStyle, TextDecoration, TextDecorationCollection};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::resizable::{h_resizable, resizable_panel, v_resizable};
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::table::{DataTable, TableEvent, TableState};
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, Disableable as _, Icon, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    FontWeight,
    App, AppContext as _, ClipboardItem, Context, DismissEvent, Entity, EventEmitter, FocusHandle,
    Focusable, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, Point, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, anchored,
    deferred, div, prelude::FluentBuilder as _, px, relative, rems,
};
use jnana_activity::ActivityView;
use jnana_connections::{ConnStatus, Connections, ConnectionsEvent};
use jnana_db::{Connection, Engine, ErrorKind, Plan, ResultSet, StreamEvent, StreamOutcome, fmt};
use jnana_ui::{AppIcon, AppPrefs, OutputDock, PaneLayout, Shortcut};
use jnana_ui::actions::{
    CancelRun, CopyCell, CopyRow, DockOutput, ExplainAnalyze, ExplainStatement, FormatSql, MaximizeOutput, NewConnection,
    OpenPalette, QUERY_CONTEXT, RESULTS_CONTEXT, RunScript, RunStatement, ShowHistory, TogglePinColumn, ToggleOutput,
};
use uuid::Uuid;

use crate::grid::ResultsGrid;
use crate::complete::SqlCompletions;
use crate::export::ExportFormat;
use crate::plan::PlanGrid;
use crate::logic::{RunTally, StepMark, derive_title, extra_keyword_ranges, first_table_name, format_sql, unbounded_write};
use crate::messages::{self, Message, Tone};
use crate::pins;

/// Numbers "Query N" titles across the app's tabs.
static NEXT_QUERY_NUMBER: AtomicUsize = AtomicUsize::new(1);

/// How often the elapsed time of a running statement is redrawn.
const TICK: Duration = Duration::from_millis(100);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueryTabEvent {
    TitleChanged,
    RunningChanged,
    /// 1-based line and column of the editor's cursor.
    CursorMoved { line: usize, col: usize },
}

/// Which output the lower pane shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputKind {
    Results,
    Messages,
    Activity,
    /// Shown once a plan has been explained.
    Plan,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RunKind {
    Statement,
    Script,
}

/// One statement's output.
struct StatementOutput {
    sql: String,
    engine: Engine,
    elapsed: Duration,
    body: OutputBody,
}

enum OutputBody {
    /// Sent to the server; nothing back yet.
    Pending,
    Rows(Entity<TableState<ResultsGrid>>),
    Affected(u64),
    Error,
}

struct Running {
    started: Instant,
    connection: Arc<Connection>,
    cancelling: bool,
    _task: Task<()>,
    _ticker: Task<()>,
}

/// The last explained plan.
struct PlanView {
    table: Entity<TableState<PlanGrid>>,
    raw: SharedString,
    analyzed: bool,
    planning_ms: Option<f64>,
    execution_ms: Option<f64>,
    show_raw: bool,
}

struct OpenMenu {
    menu: Entity<PopupMenu>,
    position: Point<Pixels>,
    _subscription: Subscription,
}

/// How much room the output panel takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PanelSize {
    Normal,
    Maximized,
    /// Only the panel's tab row shows.
    Collapsed,
}

pub struct QueryTab {
    connection: Option<Uuid>,
    number: usize,
    title: SharedString,
    editor: Entity<EditorState>,
    cursor: (usize, usize),
    output_kind: OutputKind,
    /// How much room the output panel takes under the editor.
    panel: PanelSize,
    outputs: Vec<StatementOutput>,
    selected_output: usize,
    messages: Vec<Message>,
    activity: Entity<ActivityView>,
    running: Option<Running>,
    /// A run asked for before the connection was open; starts once it is.
    pending: Option<RunKind>,
    context_menu: Option<OpenMenu>,
    /// Where the last right-click in the results landed (captured before the
    /// grid handles it), to place the cell menu.
    right_click_at: Rc<Cell<Point<Pixels>>>,
    table_subscription: Option<Subscription>,
    exporting: bool,
    /// Marks the statement (or selection) last sent to the server.
    ran_range: RangeDecorationCollection,
    /// Keyword colour for clauses the SQL grammar misses (Oracle FETCH FIRST…).
    keyword_marks: TextDecorationCollection,
    plan: Option<PlanView>,
    /// An EXPLAIN in flight.
    explaining: Option<Task<()>>,
    /// The text last sent, for "Reconnect and run again".
    last_script: Option<String>,
    reconnecting: Option<Task<()>>,
    /// A name the user gave the tab; replaces the title derived from its SQL.
    custom_title: Option<SharedString>,
    /// Long lines wrap in the editor.
    word_wrap: bool,
    /// The status row over the output is open to its statements.
    steps_open: bool,
    /// Statements the last run was asked to send.
    run_total: usize,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<QueryTabEvent> for QueryTab {}

impl QueryTab {
    pub fn new(connection: Option<Uuid>, sql: String, run_now: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("sql")
                .line_number(true)
                // SQL reads by its lines; Word wrap in the location row turns it on.
                .soft_wrap(false)
                .default_value(sql.clone())
        });
        let completions = SqlCompletions::new(cx.weak_entity());
        let ran_range = editor.update(cx, |editor, cx| {
            editor.lsp_mut().completion_provider = Some(Rc::new(completions));
            (editor.create_range_decorations_collection(Vec::new(), cx), editor.create_decorations_collection(Vec::new(), cx))
        });
        let (ran_range, keyword_marks) = ran_range;
        let activity = cx.new(|cx| ActivityView::new(window, cx));
        let connections = Connections::global(cx);
        let subscriptions = vec![
            cx.subscribe_in(&editor, window, |this, _, event: &InputEvent, _, cx| {
                // A completion list must not outlive focus: it would float
                // over dialogs and the palette.
                if matches!(event, InputEvent::Blur) {
                    this.dismiss_completions(cx);
                }
                if matches!(event, InputEvent::Change) {
                    this.update_title(cx);
                    this.mark_extra_keywords(cx);
                    // The highlight marks text as it was run; edits make it stale.
                    this.ran_range.clear(cx);
                }
            }),
            cx.observe(&editor, |this, editor, cx| {
                let p = editor.read(cx).cursor_position();
                let cursor = (p.line as usize + 1, p.character as usize + 1);
                if cursor != this.cursor {
                    this.cursor = cursor;
                    cx.emit(QueryTabEvent::CursorMoved { line: cursor.0, col: cursor.1 });
                }
            }),
            cx.subscribe_in(&connections, window, Self::on_connections_event),
            // The editor keeps its completion list open across a blur (it
            // emits no Blur while a menu is open), so close it here: a dialog
            // or the palette taking focus must not have the list float above it.
            cx.on_focus_out(&editor.focus_handle(cx), window, |this, _, _, cx| this.dismiss_completions(cx)),
            cx.observe(&activity, |_, _, cx| cx.notify()),
        ];
        let number = NEXT_QUERY_NUMBER.fetch_add(1, Ordering::Relaxed);
        let mut this = Self {
            connection,
            number,
            title: SharedString::default(),
            editor,
            cursor: (1, 1),
            output_kind: OutputKind::Results,
            panel: PanelSize::Normal,
            outputs: Vec::new(),
            selected_output: 0,
            messages: Vec::new(),
            activity,
            running: None,
            pending: None,
            context_menu: None,
            right_click_at: Rc::new(Cell::new(Point::default())),
            table_subscription: None,
            exporting: false,
            ran_range,
            keyword_marks,
            plan: None,
            explaining: None,
            last_script: None,
            reconnecting: None,
            custom_title: None,
            word_wrap: false,
            steps_open: false,
            run_total: 0,
            _subscriptions: subscriptions,
        };
        this.title = this.compute_title(cx);
        this.mark_extra_keywords(cx);
        if run_now {
            cx.defer_in(window, |this, window, cx| this.run_script(window, cx));
        }
        this
    }

    pub fn title(&self) -> SharedString {
        self.title.clone()
    }

    /// The table the tab's SQL is about (the first one it names), as
    /// written: possibly schema-qualified or quoted.
    pub fn table(&self, cx: &App) -> Option<String> {
        crate::logic::first_table_name(&self.editor.read(cx).value())
    }

    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    /// The connection this tab runs on: its own, else the active one.
    pub fn connection(&self, cx: &App) -> Option<Uuid> {
        self.connection.or_else(|| Connections::global(cx).read(cx).active())
    }

    /// Binds the tab to a connection (`None` follows the active connection).
    pub fn set_connection(&mut self, connection: Option<Uuid>, cx: &mut Context<Self>) {
        self.connection = connection;
        self.mark_extra_keywords(cx);
        cx.notify();
    }

    pub fn editor(&self) -> &Entity<EditorState> {
        &self.editor
    }

    /// The SQL in the editor.
    pub fn sql(&self, cx: &App) -> String {
        self.editor.read(cx).value().to_string()
    }

    /// The name the user gave the tab, if any.
    pub fn custom_title(&self) -> Option<&SharedString> {
        self.custom_title.as_ref()
    }

    /// Names the tab; `None` or a blank name goes back to the title derived
    /// from its SQL.
    pub fn set_custom_title(&mut self, title: Option<SharedString>, cx: &mut Context<Self>) {
        self.custom_title = title.map(|t| SharedString::from(t.trim().to_string())).filter(|t| !t.is_empty());
        self.update_title(cx);
        cx.notify();
    }

    /// Lays out the selection, else the whole editor, with `sqlformat`. The
    /// change is one undo step.
    pub fn format_sql(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let editor = self.editor.read(cx);
        let text = editor.value().to_string();
        let selection = editor.selected_range();
        if selection.is_empty() {
            if text.trim().is_empty() {
                return;
            }
            let formatted = format_sql(&text);
            if formatted == text {
                return;
            }
            self.editor.update(cx, |editor, cx| editor.replace_all(formatted, window, cx));
        } else {
            let Some(part) = text.get(selection) else { return };
            let formatted = format_sql(part);
            self.editor.update(cx, |editor, cx| editor.replace(formatted, window, cx));
        }
        self.ran_range.clear(cx);
        self.update_title(cx);
        self.mark_extra_keywords(cx);
        cx.notify();
    }

    pub fn is_word_wrap(&self) -> bool {
        self.word_wrap
    }

    /// Wraps long lines in the editor, or stops wrapping them.
    pub fn toggle_word_wrap(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.word_wrap = !self.word_wrap;
        let wrap = self.word_wrap;
        self.editor.update(cx, |editor, cx| editor.set_soft_wrap(wrap, window, cx));
        cx.notify();
    }

    /// Opens the editor's find bar (⌘F in the editor does the same).
    pub fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor.focus_handle(cx).focus(window, cx);
        self.editor.update(cx, |editor, cx| editor.open_search(false, cx));
        cx.notify();
    }

    pub fn is_find_open(&self, cx: &App) -> bool {
        self.editor.read(cx).search_session().open
    }

    /// Only the output panel's tab row shows.
    pub fn is_output_hidden(&self) -> bool {
        self.panel == PanelSize::Collapsed
    }

    pub fn is_output_maximized(&self) -> bool {
        self.panel == PanelSize::Maximized
    }

    /// Hides the output panel down to its tab row, or shows it again (⇧⌘J).
    pub fn toggle_output(&mut self, cx: &mut Context<Self>) {
        let next = if self.panel == PanelSize::Collapsed { PanelSize::Normal } else { PanelSize::Collapsed };
        self.set_panel(next, cx);
    }

    /// Gives the output panel the whole tab, or gives the editor back (⇧⌘M).
    pub fn toggle_maximize_output(&mut self, cx: &mut Context<Self>) {
        let next = if self.panel == PanelSize::Maximized { PanelSize::Normal } else { PanelSize::Maximized };
        self.set_panel(next, cx);
    }

    /// Docks the output panel under the editor or beside it, for every tab;
    /// the panel shows at its normal size there.
    pub fn dock_output(&mut self, dock: OutputDock, window: &mut Window, cx: &mut Context<Self>) {
        PaneLayout::update(cx, |layout| layout.set_output_dock(dock));
        self.set_panel(PanelSize::Normal, cx);
        window.refresh();
    }

    /// Moves the output panel to the other side (⇧⌘\).
    pub fn toggle_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dock = PaneLayout::global(cx).output_dock().toggled();
        self.dock_output(dock, window, cx);
    }

    pub fn output_kind(&self) -> OutputKind {
        self.output_kind
    }

    /// Shows one of the outputs (the shell's ⌘J shows Activity).
    pub fn set_output_kind(&mut self, kind: OutputKind, cx: &mut Context<Self>) {
        self.output_kind = kind;
        // Asking for an output shows it.
        if self.panel == PanelSize::Collapsed {
            self.panel = PanelSize::Normal;
        }
        cx.notify();
    }

    /// Shows an execution plan in the Plan output (Explain / Explain analyze
    /// call this once `Connection::explain` lands).
    pub fn show_plan(&mut self, plan: Plan, window: &mut Window, cx: &mut Context<Self>) {
        let grid = PlanGrid::new(&plan.root);
        let table = cx.new(|cx| TableState::new(grid, window, cx).row_selectable(true).col_movable(false).sortable(false));
        self.plan = Some(PlanView {
            table,
            raw: plan.raw.into(),
            analyzed: plan.analyzed,
            planning_ms: plan.planning_ms,
            execution_ms: plan.execution_ms,
            show_raw: false,
        });
        self.output_kind = OutputKind::Plan;
        cx.notify();
    }

    /// Explains the selection, else the statement at the cursor. With
    /// `analyze` the server runs it; a statement that may write asks first
    /// (the server also refuses writes outside a transaction).
    pub fn explain(&mut self, analyze: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.explain_checked(analyze, false, window, cx);
    }

    fn explain_checked(&mut self, analyze: bool, confirmed: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_completions(cx);
        if self.running.is_some() || self.explaining.is_some() {
            return;
        }
        let Some(id) = self.connection(cx) else {
            self.show_problem("Choose a connection first", Some("Pick one in the sidebar, or add one with “New connection…”.".into()), cx);
            return;
        };
        let connections = Connections::global(cx);
        let Some(connection) = connections.read(cx).connection(id) else {
            self.show_problem("Not connected", Some("Connect, then explain again.".into()), cx);
            if !matches!(connections.read(cx).status(id), ConnStatus::Connecting) {
                connections.update(cx, |c, cx| c.connect(id, cx));
            }
            return;
        };
        let editor = self.editor.read(cx);
        let text = editor.value().to_string();
        let selection = editor.selected_range();
        let range = if selection.is_empty() {
            jnana_db::sql::statement_at(&text, editor.cursor(), connection.engine())
        } else {
            Some(selection)
        };
        let Some(range) = range else { return };
        let stmt = text[range.clone()].trim().to_string();
        if stmt.is_empty() {
            return;
        }
        let verb = messages::verb(&stmt);
        let reads = matches!(verb.as_str(), "SELECT" | "WITH" | "VALUES" | "TABLE" | "SHOW");
        if analyze && !reads && !confirmed {
            let this = cx.entity().downgrade();
            let title = format!("Run {verb} to measure its plan?");
            window.open_alert_dialog(cx, move |dialog, _, _| {
                let this = this.clone();
                dialog
                    .confirm()
                    .title(SharedString::from(title.clone()))
                    .description("Explain analyze executes the statement on the server, with its effects.")
                    .ok_text("Explain analyze")
                    .ok_variant(ButtonVariant::Danger)
                    .cancel_text("Cancel")
                    .on_ok(move |_, window, cx| {
                        _ = this.update(cx, |this, cx| this.explain_checked(true, true, window, cx));
                        true
                    })
            });
            return;
        }
        let color = cx.theme().primary.opacity(0.1);
        self.ran_range.set(vec![RangeDecoration::new(range).with_style(RangeDecorationStyle::Fill).with_color(color)], cx);
        let sql = stmt.clone();
        let work = jnana_ui::on_tokio(cx, async move { connection.explain(&sql, analyze).await });
        self.explaining = Some(cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            _ = this.update_in(cx, |this, window, cx| {
                this.explaining = None;
                match result {
                    Ok(plan) => this.show_plan(plan, window, cx),
                    Err(e) => {
                        let what = if analyze { "Explain analyze failed" } else { "Explain failed" };
                        this.show_problem(what, Some(format!("{e:#}")), cx);
                    }
                }
                Connections::global(cx).update(cx, |c, cx| c.notify_activity(cx));
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Reopens the session after it was lost; with `run_again`, then sends the
    /// statements of the failed run again. Nothing re-runs without this click.
    fn reconnect(&mut self, run_again: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.reconnecting.is_some() || self.running.is_some() {
            return;
        }
        let Some(id) = self.connection(cx) else { return };
        let connections = Connections::global(cx);
        let Some(connection) = connections.read(cx).connection(id) else {
            // No session object at all: open a new one the usual way.
            connections.update(cx, |c, cx| c.connect(id, cx));
            return;
        };
        let conn = connection.clone();
        let work = jnana_ui::on_tokio(cx, async move { conn.reconnect().await });
        self.reconnecting = Some(cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            _ = this.update_in(cx, |this, window, cx| {
                this.reconnecting = None;
                Connections::global(cx).update(cx, |c, cx| c.notify_activity(cx));
                for m in &mut this.messages {
                    m.session_lost = false;
                }
                match result {
                    Ok(()) => {
                        this.messages.push(Message::new(Tone::Success, "Reconnected", None));
                        if run_again && let Some(script) = this.last_script.clone() {
                            let row_limit = Connections::global(cx).read(cx).row_limit(cx);
                            let total = jnana_db::sql::split_statements(&script, connection.engine()).len();
                            this.launch(script, total, connection, row_limit, window, cx);
                        }
                    }
                    Err(e) => this.messages.push(Message::new(Tone::Error, "Couldn’t reconnect", Some(format!("{e:#}")))),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn on_explain(&mut self, _: &ExplainStatement, window: &mut Window, cx: &mut Context<Self>) {
        self.explain(false, window, cx);
    }

    fn on_explain_analyze(&mut self, _: &ExplainAnalyze, window: &mut Window, cx: &mut Context<Self>) {
        self.explain(true, window, cx);
    }

    fn toggle_raw_plan(&mut self, cx: &mut Context<Self>) {
        if let Some(plan) = self.plan.as_mut() {
            plan.show_raw = !plan.show_raw;
            cx.notify();
        }
    }

    /// "Planning 0.12 ms | Execution 3.40 ms" and the Tree/Raw switch.
    fn render_plan_receipt(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let plan = self.plan.as_ref()?;
        let theme = cx.theme().clone();
        let figure = |label: &'static str, ms: f64| {
            let (value, unit) = split_duration(&fmt::duration(Duration::from_secs_f64(ms.max(0.0) / 1000.0)));
            h_flex()
                .gap_1()
                .child(label)
                .child(div().font_family(theme.mono_font_family.clone()).text_color(theme.foreground).child(value))
                .child(unit)
        };
        let divider = || div().w(px(1.)).h(rems(0.875)).bg(theme.border);
        let mut row = h_flex().gap_3().text_xs().text_color(theme.muted_foreground);
        let mut first = true;
        for (label, ms) in [("Planning", plan.planning_ms), ("Execution", plan.execution_ms)] {
            if let Some(ms) = ms {
                if !first {
                    row = row.child(divider());
                }
                row = row.child(figure(label, ms));
                first = false;
            }
        }
        if !plan.analyzed {
            if !first {
                row = row.child(divider());
            }
            row = row.child("Estimated, not run");
        }
        Some(
            row.child(
                Button::new("plan-raw")
                    .small()
                    .outline()
                    .label(if plan.show_raw { "Tree" } else { "Raw" })
                    .tooltip(if plan.show_raw { "Show the plan as a tree" } else { "Show the plan as the server returned it" })
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_raw_plan(cx))),
            ),
        )
    }

    /// Runs the selection when there is one, else the statement at the cursor.
    pub fn run_statement(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.start(RunKind::Statement, window, cx);
    }

    pub fn run_script(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.start(RunKind::Script, window, cx);
    }

    /// Asks the server to cancel the running statement. The run ends when the
    /// server answers the statement with its cancellation error.
    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        self.pending = None;
        let Some(running) = self.running.as_mut() else { return };
        if running.cancelling {
            return;
        }
        running.cancelling = true;
        let connection = running.connection.clone();
        let request = jnana_ui::on_tokio(cx, async move { connection.cancel().await });
        cx.spawn(async move |this, cx| {
            let result = request.await;
            _ = this.update(cx, |this, cx| {
                match result {
                    Ok(()) => this.messages.push(Message::new(Tone::Info, "Cancel requested", None)),
                    Err(e) => {
                        if let Some(r) = this.running.as_mut() {
                            r.cancelling = false;
                        }
                        this.messages.push(Message::new(Tone::Error, "Couldn’t cancel the statement", Some(format!("{e:#}"))));
                    }
                }
                Connections::global(cx).update(cx, |c, cx| c.notify_activity(cx));
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn compute_title(&self, cx: &App) -> SharedString {
        if let Some(title) = &self.custom_title {
            return title.clone();
        }
        derive_title(&self.editor.read(cx).value())
            .unwrap_or_else(|| format!("Query {}", self.number))
            .into()
    }

    fn update_title(&mut self, cx: &mut Context<Self>) {
        let title = self.compute_title(cx);
        if title != self.title {
            self.title = title;
            cx.emit(QueryTabEvent::TitleChanged);
        }
    }

    fn on_connections_event(&mut self, _: &Entity<Connections>, event: &ConnectionsEvent, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(event, ConnectionsEvent::ActiveChanged(_)) {
            self.mark_extra_keywords(cx);
        }
        let ConnectionsEvent::StatusChanged(id) = event else { return };
        let Some(kind) = self.pending else { return };
        if self.connection(cx) != Some(*id) {
            return;
        }
        match Connections::global(cx).read(cx).status(*id) {
            ConnStatus::Connected => {
                self.pending = None;
                self.start(kind, window, cx);
            }
            ConnStatus::Failed(e) => {
                self.pending = None;
                self.show_problem("Couldn’t connect", Some(e), cx);
            }
            _ => {}
        }
    }

    fn show_problem(&mut self, title: &str, body: Option<String>, cx: &mut Context<Self>) {
        self.messages = vec![Message::new(Tone::Error, title, body)];
        self.output_kind = OutputKind::Messages;
        cx.notify();
    }

    /// Colours multi-word clauses the grammar does not know, for the tab's engine.
    fn mark_extra_keywords(&self, cx: &mut Context<Self>) {
        const MAX_BYTES: usize = 256 * 1024;
        let engine = self
            .connection(cx)
            .and_then(|id| Connections::global(cx).read(cx).profile(id).map(|p| p.engine))
            .unwrap_or(Engine::Postgres);
        let text = self.editor.read(cx).value();
        let Some(style) = cx.theme().highlight_theme.style("keyword") else { return };
        let marks = if text.len() > MAX_BYTES { Vec::new() } else { extra_keyword_ranges(&text, engine) };
        self.keyword_marks.set(marks.into_iter().map(|r| TextDecoration::new(r, style)).collect(), cx);
    }

    fn dismiss_completions(&self, cx: &mut Context<Self>) {
        self.editor.update(cx, |editor, cx| editor.dismiss_completion_overlay(cx));
    }

    fn start(&mut self, kind: RunKind, window: &mut Window, cx: &mut Context<Self>) {
        self.start_checked(kind, false, window, cx);
    }

    /// Starts a run; `confirmed` skips the check for writes without WHERE.
    fn start_checked(&mut self, kind: RunKind, confirmed: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_completions(cx);
        if self.running.is_some() {
            return;
        }
        let Some(id) = self.connection(cx) else {
            self.show_problem("Choose a connection first", Some("Pick one in the sidebar, or add one with “New connection…”.".into()), cx);
            return;
        };
        let connections = Connections::global(cx);
        let Some(connection) = connections.read(cx).connection(id) else {
            match connections.read(cx).status(id) {
                ConnStatus::Connecting => self.pending = Some(kind),
                ConnStatus::Failed(e) => {
                    self.pending = Some(kind);
                    self.messages = vec![Message::new(Tone::Info, "Reconnecting…", Some(e))];
                    connections.update(cx, |c, cx| c.connect(id, cx));
                }
                _ => {
                    self.pending = Some(kind);
                    connections.update(cx, |c, cx| c.connect(id, cx));
                }
            }
            cx.notify();
            return;
        };
        let row_limit = connections.read(cx).row_limit(cx);
        let editor = self.editor.read(cx);
        let text = editor.value().to_string();
        let selection = editor.selected_range();
        let cursor = editor.cursor();
        if text.trim().is_empty() {
            return;
        }
        let ran = match kind {
            RunKind::Statement if !selection.is_empty() => Some(selection.clone()),
            RunKind::Statement => jnana_db::sql::statement_at(&text, cursor, connection.engine()),
            RunKind::Script => None,
        };
        match &ran {
            Some(range) => {
                let color = cx.theme().primary.opacity(0.1);
                self.ran_range.set(vec![RangeDecoration::new(range.clone()).with_style(RangeDecorationStyle::Fill).with_color(color)], cx);
            }
            None => self.ran_range.clear(cx),
        }

        let script = match kind {
            RunKind::Statement if !selection.is_empty() => text.get(selection).unwrap_or_default().to_string(),
            RunKind::Statement => match &ran {
                Some(range) => text[range.clone()].to_string(),
                None => String::new(),
            },
            RunKind::Script => text,
        };
        let statements = jnana_db::sql::split_statements(&script, connection.engine());
        let total = statements.len();
        if total == 0 {
            self.messages = vec![Message::new(Tone::Info, "Nothing to run", Some("The editor holds no statement at the cursor.".into()))];
            self.output_kind = OutputKind::Messages;
            cx.notify();
            return;
        }
        if !confirmed && AppPrefs::global(cx).is_confirm_unsafe_dml()
            && let Some((verb, table)) = statements.iter().find_map(|s| unbounded_write(s))
        {
            self.confirm_unbounded_write(kind, &verb, table.as_deref(), window, cx);
            return;
        }
        self.launch(script, total, connection, row_limit, window, cx);
    }

    /// Sends `script` (already checked and confirmed) and streams its results.
    fn launch(&mut self, script: String, total: usize, connection: Arc<Connection>, row_limit: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.last_script = Some(script.clone());
        // Rows arrive in chunks while the statement runs; the grid grows in place.
        let (tx, mut rx) = tokio::sync::mpsc::channel::<StreamEvent>(16);
        let conn = connection.clone();
        let work = jnana_ui::on_tokio(cx, async move { conn.run_streaming(&script, row_limit, tx).await });
        let task = cx.spawn_in(window, async move |this, cx| {
            while let Some(event) = rx.recv().await {
                if this.update_in(cx, |this, window, cx| this.on_stream_event(event, row_limit, window, cx)).is_err() {
                    return;
                }
            }
            work.await;
            _ = this.update_in(cx, |this, window, cx| this.finish(total, window, cx));
        });
        let ticker = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let running = this.update(cx, |this, cx| {
                    cx.notify();
                    this.running.is_some()
                });
                if !matches!(running, Ok(true)) {
                    break;
                }
            }
        });
        self.outputs.clear();
        self.selected_output = 0;
        self.table_subscription = None;
        self.messages.clear();
        self.run_total = total;
        self.steps_open = false;
        // A run's output is the next thing to read.
        if self.panel == PanelSize::Collapsed {
            self.panel = PanelSize::Normal;
        }
        self.running = Some(Running {
            started: Instant::now(),
            connection,
            cancelling: false,
            _task: task,
            _ticker: ticker,
        });
        self.context_menu = None;
        cx.emit(QueryTabEvent::RunningChanged);
        cx.notify();
    }

    /// Asks before an UPDATE or DELETE that has no WHERE clause.
    fn confirm_unbounded_write(&mut self, kind: RunKind, verb: &str, table: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let title = match table {
            Some(t) => format!("Run {verb} on every row of {t}?"),
            None => format!("Run {verb} on every row?"),
        };
        let this = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let this = this.clone();
            dialog
                .confirm()
                .title(SharedString::from(title.clone()))
                .description("The statement has no WHERE clause, so it changes the whole table.")
                .ok_text("Run anyway")
                .ok_variant(ButtonVariant::Danger)
                .cancel_text("Cancel")
                .on_ok(move |_, window, cx| {
                    _ = this.update(cx, |this, cx| this.start_checked(kind, true, window, cx));
                    true
                })
        });
    }

    fn on_stream_event(&mut self, event: StreamEvent, row_limit: usize, window: &mut Window, cx: &mut Context<Self>) {
        let engine = match &self.running {
            Some(r) => r.connection.engine(),
            None => return,
        };
        match event {
            StreamEvent::Started { sql, .. } => {
                self.outputs.push(StatementOutput { sql, engine, elapsed: Duration::ZERO, body: OutputBody::Pending });
            }
            StreamEvent::Columns { stmt, columns } => {
                let connection = self.connection(cx);
                let Some(output) = self.outputs.get_mut(stmt) else { return };
                let rs = ResultSet { columns, cells: Vec::new(), truncated: false };
                let mut grid = ResultsGrid::new(rs, window, cx);
                let key = pins::pin_key(connection, &output.sql, output.engine, grid.column_names());
                grid.restore_pins(key, cx);
                output.body = OutputBody::Rows(cx.new(|cx| {
                    TableState::new(grid, window, cx)
                        .cell_selectable(true)
                        .row_selectable(true)
                        .row_header(false)
                        .col_movable(false)
                        .sortable(true)
                }));
                // Follow the newest result set as it arrives.
                self.select_output(stmt, window, cx);
                self.output_kind = OutputKind::Results;
            }
            StreamEvent::Rows { stmt, cells } => {
                let Some(OutputBody::Rows(table)) = self.outputs.get(stmt).map(|o| &o.body) else { return };
                table.update(cx, |table, cx| {
                    let first = table.delegate().row_count() == 0;
                    table.delegate_mut().append_rows(cells, false);
                    if first {
                        // Size columns to real values, not just headers.
                        table.delegate_mut().fit_to_sample(window, cx);
                        table.refresh(cx);
                    }
                    cx.notify();
                });
            }
            StreamEvent::Done { stmt, summary } => {
                let mut message = messages::for_summary(&summary, row_limit);
                message.session_lost = summary.error_kind == Some(ErrorKind::SessionLost);
                self.messages.push(message);
                let Some(output) = self.outputs.get_mut(stmt) else { return };
                output.elapsed = summary.elapsed;
                match summary.outcome {
                    StreamOutcome::Rows { truncated, .. } => {
                        if let OutputBody::Rows(table) = &output.body {
                            table.update(cx, |t, cx| {
                                t.delegate_mut().set_truncated(truncated);
                                cx.notify();
                            });
                        }
                    }
                    StreamOutcome::Affected(n) => output.body = OutputBody::Affected(n),
                    StreamOutcome::Error(_) => output.body = OutputBody::Error,
                }
            }
        }
        cx.notify();
    }

    fn finish(&mut self, total: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.running.take().is_none() {
            return;
        }
        let failed = self.outputs.iter().any(|o| matches!(o.body, OutputBody::Error));
        if failed && let Some(note) = messages::script_stopped(self.outputs.len(), total) {
            self.messages.push(note);
        }
        // Show the last result with rows: in a script that is usually the one asked for.
        let last_rows = self.outputs.iter().rposition(|o| matches!(o.body, OutputBody::Rows(_)));
        self.select_output(last_rows.unwrap_or(self.outputs.len().saturating_sub(1)), window, cx);
        self.output_kind = if failed || last_rows.is_none() { OutputKind::Messages } else { OutputKind::Results };

        Connections::global(cx).update(cx, |c, cx| c.notify_activity(cx));
        cx.emit(QueryTabEvent::RunningChanged);
        cx.notify();
    }

    fn select_output(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.selected_output = ix;
        self.context_menu = None;
        self.table_subscription = self.selected_table().map(|table| {
            cx.subscribe_in(&table, window, |this, table, event: &TableEvent, window, cx| {
                if let TableEvent::RightClickedCell(_, _) = event {
                    this.open_cell_menu(table.clone(), window, cx);
                }
            })
        });
        cx.notify();
    }

    fn selected_table(&self) -> Option<Entity<TableState<ResultsGrid>>> {
        match &self.outputs.get(self.selected_output)?.body {
            OutputBody::Rows(t) => Some(t.clone()),
            _ => None,
        }
    }

    fn open_cell_menu(&mut self, table: Entity<TableState<ResultsGrid>>, window: &mut Window, cx: &mut Context<Self>) {
        // The grid selects what was right-clicked, so the copy actions act on it.
        if let Some((row, col)) = table.read(cx).right_clicked_cell() {
            table.update(cx, |t, cx| t.set_selected_cell(row, col, cx));
        }
        let focus = table.focus_handle(cx);
        // The column right-clicked, unless it is the row-number column.
        let pin = {
            let state = table.read(cx);
            let grid = state.delegate();
            state.right_clicked_cell().and_then(|(_, col)| grid.data_col(col)).map(|c| grid.is_pinned(c))
        };
        let menu = PopupMenu::build(window, cx, move |menu, _, _| {
            let menu = menu.action_context(focus).menu("Copy cell", Box::new(CopyCell)).menu("Copy row", Box::new(CopyRow));
            match pin {
                Some(pinned) => menu
                    .separator()
                    .menu(if pinned { "Unpin column" } else { "Pin column" }, Box::new(TogglePinColumn)),
                None => menu,
            }
        });
        menu.focus_handle(cx).focus(window, cx);
        let subscription = cx.subscribe_in(&menu, window, |this, _, _: &DismissEvent, _, cx| {
            this.context_menu = None;
            cx.notify();
        });
        self.context_menu = Some(OpenMenu { menu, position: self.right_click_at.get(), _subscription: subscription });
        cx.notify();
    }

    /// Asks where to save, then formats and writes the shown result off the
    /// UI thread. The rows are shared with the grid, not copied.
    pub fn export(&mut self, format: ExportFormat, window: &mut Window, cx: &mut Context<Self>) {
        let Some(table) = self.selected_table() else { return };
        if self.exporting {
            return;
        }
        let Some(output) = self.outputs.get(self.selected_output) else { return };
        let engine = output.engine;
        let target = first_table_name(&output.sql).unwrap_or_else(|| "exported_rows".into());
        let rows = table.read(cx).delegate().export_rows();
        let directory = std::env::var_os("HOME").map(PathBuf::from).or_else(|| std::env::current_dir().ok()).unwrap_or_default();
        let name = format!("{}.{}", file_stem(&self.title), format.extension());
        let path = cx.prompt_for_new_path(&directory, Some(&name));
        self.exporting = true;
        cx.spawn_in(window, async move |this, cx| {
            let outcome = match path.await {
                Ok(Ok(Some(path))) => {
                    let count = rows.len();
                    let written = cx
                        .background_spawn(async move {
                            let text = match format {
                                ExportFormat::Csv => rows.to_csv(),
                                ExportFormat::Json => rows.to_json(),
                                ExportFormat::SqlInsert => rows.to_inserts(&target, engine),
                            };
                            std::fs::write(&path, text).map(|()| path)
                        })
                        .await;
                    let rows = count;
                    Some(match written {
                        Ok(path) => Notification::success(format!(
                            "Exported {} row{} to {}",
                            fmt::count(rows as u64),
                            if rows == 1 { "" } else { "s" },
                            path.display()
                        )),
                        Err(e) => Notification::error(format!("Couldn’t export: {e}")),
                    })
                }
                // No save dialog on this system (e.g. Linux without a desktop
                // portal): save next to the user's other downloads instead.
                Ok(Err(_)) => {
                    let count = rows.len();
                    let written = cx
                        .background_spawn(async move {
                            let path = fallback_export_path(&directory, &name);
                            let text = match format {
                                ExportFormat::Csv => rows.to_csv(),
                                ExportFormat::Json => rows.to_json(),
                                ExportFormat::SqlInsert => rows.to_inserts(&target, engine),
                            };
                            std::fs::write(&path, text).map(|()| path)
                        })
                        .await;
                    Some(match written {
                        Ok(path) => Notification::success(format!(
                            "Exported {} row{} to {}",
                            fmt::count(count as u64),
                            if count == 1 { "" } else { "s" },
                            path.display()
                        )),
                        Err(e) => Notification::error(format!("Couldn’t export: {e}")),
                    })
                }
                _ => None, // cancelled
            };
            _ = this.update_in(cx, |this, window, cx| {
                this.exporting = false;
                if let Some(note) = outcome {
                    window.push_notification(note, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn copy_cell(&mut self, _: &CopyCell, _: &mut Window, cx: &mut Context<Self>) {
        let Some(table) = self.selected_table() else { return };
        let state = table.read(cx);
        let grid = state.delegate();
        let text = match state.selected_cell() {
            Some((row, col)) => match grid.data_col(col) {
                Some(c) => grid.value(row, c).unwrap_or_default().to_string(),
                None => grid.row_tsv(row),
            },
            None => match state.selected_row() {
                Some(row) => grid.row_tsv(row),
                None => return,
            },
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    fn copy_row(&mut self, _: &CopyRow, _: &mut Window, cx: &mut Context<Self>) {
        let Some(table) = self.selected_table() else { return };
        let state = table.read(cx);
        let Some(row) = state.selected_cell().map(|(r, _)| r).or(state.selected_row()) else { return };
        cx.write_to_clipboard(ClipboardItem::new_string(state.delegate().row_tsv(row)));
    }

    /// Pins the selected cell's column, or unpins it.
    fn toggle_pin_column(&mut self, _: &TogglePinColumn, _: &mut Window, cx: &mut Context<Self>) {
        let Some(table) = self.selected_table() else { return };
        table.update(cx, |state, cx| {
            let Some(c) = state.selected_cell().and_then(|(_, col)| state.delegate().data_col(col)) else { return };
            ResultsGrid::change_pins(state, cx, |grid| grid.toggle_pin(c));
        });
    }

    fn on_run_statement(&mut self, _: &RunStatement, window: &mut Window, cx: &mut Context<Self>) {
        self.run_statement(window, cx);
    }

    fn on_run_script(&mut self, _: &RunScript, window: &mut Window, cx: &mut Context<Self>) {
        self.run_script(window, cx);
    }

    fn on_cancel(&mut self, _: &CancelRun, _: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_completions(cx);
        if self.running.is_some() || self.pending.is_some() {
            self.cancel(cx);
        } else {
            cx.propagate();
        }
    }

    // -----------------------------------------------------------------------
    // Rendering
    // -----------------------------------------------------------------------

    fn render_output_bar(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        // A quiet count right after the label, part of the tab's text.
        let count = |text: String| div().ml_1p5().text_xs().text_color(theme.muted_foreground).child(text);
        let activity_count = self.activity.read(cx).count(cx);
        let selected = match self.output_kind {
            OutputKind::Results => 0,
            OutputKind::Messages => 1,
            OutputKind::Activity => 2,
            OutputKind::Plan => 3,
        };
        let entity = cx.entity().downgrade();
        let status = match &self.running {
            Some(running) => Some(self.render_running(running, window, cx).into_any_element()),
            None if self.explaining.is_some() => Some(
                div().text_xs().text_color(theme.muted_foreground).child("Explaining…").into_any_element(),
            ),
            None if self.output_kind == OutputKind::Results => self.render_receipt(cx).map(|r| r.into_any_element()),
            None if self.output_kind == OutputKind::Plan => self.render_plan_receipt(cx).map(|r| r.into_any_element()),
            None => None,
        };
        // The same tab bar as the query tabs above: full width, one hairline.
        TabBar::new("output-kind")
            .w_full()
            .selected_index(selected)
            .child(Tab::new().label("Results"))
            .child(Tab::new().label("Messages").when(!self.messages.is_empty(), |t| t.child(count(self.messages.len().to_string()))))
            .child(Tab::new().label("Activity").when(activity_count > 0, |t| t.child(count(fmt::count(activity_count as u64)))))
            .when(self.plan.is_some(), |bar| bar.child(Tab::new().label("Plan")))
            .on_click(move |ix, _, cx| {
                let kind = match ix {
                    0 => OutputKind::Results,
                    1 => OutputKind::Messages,
                    2 => OutputKind::Activity,
                    _ => OutputKind::Plan,
                };
                _ = entity.update(cx, |this, cx| this.set_output_kind(kind, cx));
            })
            .suffix(
                h_flex()
                    .gap_3()
                    .px_3()
                    .items_center()
                    // Docked beside the editor the row is narrow: the status row
                    // lists the statements instead.
                    .when(self.outputs.len() > 1 && !self.is_narrow(cx), |this| this.child(self.render_output_picker(cx)))
                    .children(status)
                    .child(self.render_panel_controls(cx)),
            )
    }

    /// The panel's options ("⋯": where it docks), then maximize (or restore)
    /// and hide (or show), at the end of its tab row as on the Claude desktop
    /// app's panes.
    fn render_panel_controls(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = self.panel;
        let (size_icon, size_label) = match panel {
            PanelSize::Maximized => (AppIcon::Restore, "Restore panel"),
            _ => (AppIcon::Maximize, "Maximize panel"),
        };
        let (fold_icon, fold_label) = match panel {
            PanelSize::Collapsed => (IconName::ChevronUp, "Show panel"),
            _ => (IconName::ChevronDown, "Hide panel"),
        };
        let dock = PaneLayout::global(cx).output_dock();
        let entity = cx.entity().downgrade();
        h_flex()
            .gap_0p5()
            .child(
                Button::new("panel-options")
                    .ghost()
                    .xsmall()
                    .icon(AppIcon::More)
                    .accessibility_label("Panel options")
                    .tooltip("Panel options")
                    .dropdown_menu(move |menu, _, _| {
                        let maximized = panel == PanelSize::Maximized;
                        let (bottom, right, fill) = (entity.clone(), entity.clone(), entity.clone());
                        menu.label("Dock panel")
                            .item(PopupMenuItem::new("Bottom").checked(!maximized && dock == OutputDock::Bottom).on_click(
                                move |_, window, cx| {
                                    _ = bottom.update(cx, |this, cx| this.dock_output(OutputDock::Bottom, window, cx));
                                },
                            ))
                            .item(
                                PopupMenuItem::new("Right")
                                    .checked(!maximized && dock == OutputDock::Right)
                                    .action(Box::new(DockOutput))
                                    .on_click(move |_, window, cx| {
                                        _ = right.update(cx, |this, cx| this.dock_output(OutputDock::Right, window, cx));
                                    }),
                            )
                            .item(
                                PopupMenuItem::new("Fill (maximize)")
                                    .checked(maximized)
                                    .action(Box::new(MaximizeOutput))
                                    .on_click(move |_, _, cx| {
                                        _ = fill.update(cx, |this, cx| this.toggle_maximize_output(cx));
                                    }),
                            )
                    }),
            )
            .child(
                Button::new("panel-size")
                    .ghost()
                    .xsmall()
                    .icon(size_icon)
                    .accessibility_label(size_label)
                    .tooltip_with_action(size_label, &MaximizeOutput, None)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_maximize_output(cx))),
            )
            .child(
                Button::new("panel-fold")
                    .ghost()
                    .xsmall()
                    .icon(fold_icon)
                    .accessibility_label(fold_label)
                    .tooltip_with_action(fold_label, &ToggleOutput, None)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_output(cx))),
            )
    }

    /// The output panel sits beside the editor, at its normal width.
    fn is_narrow(&self, cx: &App) -> bool {
        self.panel == PanelSize::Normal && PaneLayout::global(cx).output_dock() == OutputDock::Right
    }

    fn set_panel(&mut self, panel: PanelSize, cx: &mut Context<Self>) {
        self.panel = panel;
        cx.notify();
    }

    fn render_output_picker(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let current = &self.outputs[self.selected_output];
        let label = format!("Statement {} of {}", self.selected_output + 1, self.outputs.len());
        let items: Vec<(usize, String)> = self
            .outputs
            .iter()
            .enumerate()
            .map(|(i, o)| (i, format!("{}  {}", i + 1, output_summary(o, cx))))
            .collect();
        let entity = cx.entity().downgrade();
        Button::new("output-picker")
            .small()
            .ghost()
            .label(label)
            .dropdown_caret(true)
            .tooltip(SharedString::from(single_line(&current.sql, 120)))
            .dropdown_menu(move |mut menu, _, _| {
                for (i, text) in &items {
                    let i = *i;
                    let entity = entity.clone();
                    menu = menu.item(PopupMenuItem::new(text.clone()).on_click(move |_, window, cx| {
                        _ = entity.update(cx, |this, cx| this.select_output(i, window, cx));
                    }));
                }
                menu
            })
    }

    fn render_running(&self, running: &Running, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let label = if running.cancelling { "Cancelling…" } else { "Running…" };
        // Rows fetched so far, counting up while they stream in.
        let fetched = match self.outputs.get(self.selected_output).map(|o| &o.body) {
            Some(OutputBody::Rows(t)) => Some(t.read(cx).delegate().row_count()),
            _ => None,
        };
        h_flex()
            .gap_3()
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(label)
            .children(fetched.map(|n| {
                h_flex()
                    .gap_1()
                    .child(div().font_family(theme.mono_font_family.clone()).text_color(theme.foreground).child(SharedString::from(fmt::count(n as u64))))
                    .child(if n == 1 { "row" } else { "rows" })
            }))
            .child(
                div()
                    .font_family(theme.mono_font_family.clone())
                    .text_color(theme.foreground)
                    .child(SharedString::from(fmt::duration(running.started.elapsed()))),
            )
            .child(
                Button::new("cancel-run")
                    .small()
                    .outline()
                    .icon(AppIcon::Stop)
                    .label("Cancel")
                    .disabled(running.cancelling)
                    .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
            )
    }

    /// "1,000 rows | 12.4 ms | Stopped at the 1,000-row limit".
    fn render_receipt(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let theme = cx.theme().clone();
        let output = self.outputs.get(self.selected_output)?;
        let figure = |value: String, unit: &'static str| {
            h_flex()
                .gap_1()
                .child(div().font_family(theme.mono_font_family.clone()).text_color(theme.foreground).child(value))
                .child(unit)
        };
        let divider = || div().w(px(1.)).h(rems(0.875)).bg(theme.border);
        let (value, unit) = split_duration(&fmt::duration(output.elapsed));
        let mut row = h_flex().gap_3().text_xs().text_color(theme.muted_foreground);
        match &output.body {
            OutputBody::Rows(table) => {
                let grid = table.read(cx).delegate();
                let n = grid.row_count();
                row = row.child(figure(fmt::count(n as u64), if n == 1 { "row" } else { "rows" }));
                row = row.child(divider()).child(figure(value, unit));
                if grid.truncated() {
                    row = row.child(divider()).child(
                        h_flex()
                            .gap_1()
                            .text_color(theme.warning)
                            .child(Icon::new(AppIcon::Stop).xsmall())
                            .child(SharedString::from(format!("Stopped at the {}-row limit", fmt::count(n as u64)))),
                    );
                }
                let entity = cx.entity().downgrade();
                row = row.when(!self.is_narrow(cx), |row| row.child(
                    Button::new("export")
                        .small()
                        .outline()
                        .icon(AppIcon::Export)
                        .label("Export…")
                        .disabled(self.exporting)
                        .dropdown_menu(move |mut menu, _, _| {
                            for format in ExportFormat::ALL {
                                let entity = entity.clone();
                                menu = menu.item(PopupMenuItem::new(format.menu_label()).on_click(move |_, window, cx| {
                                    _ = entity.update(cx, |this, cx| this.export(format, window, cx));
                                }));
                            }
                            menu
                        }),
                ));
            }
            OutputBody::Affected(n) => {
                row = row.child(figure(fmt::count(*n), if *n == 1 { "row affected" } else { "rows affected" }));
                row = row.child(divider()).child(figure(value, unit));
            }
            OutputBody::Error => {
                row = row
                    .child(h_flex().gap_1().text_color(theme.danger).child(Icon::new(AppIcon::Error).xsmall()).child("Failed"))
                    .child(divider())
                    .child(figure(value, unit));
            }
            OutputBody::Pending => return None,
        }
        Some(row)
    }

    fn render_results(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let Some(output) = self.outputs.get(self.selected_output) else {
            if self.running.is_some() {
                return empty_state("Waiting for the server…", cx).into_any_element();
            }
            return self.render_start_commands(cx).into_any_element();
        };
        match &output.body {
            OutputBody::Rows(table) => {
                let at = self.right_click_at.clone();
                div()
                    .id("results-grid")
                    .key_context(RESULTS_CONTEXT)
                    .on_action(cx.listener(Self::copy_cell))
                    .on_action(cx.listener(Self::copy_row))
                    .on_action(cx.listener(Self::toggle_pin_column))
                    .size_full()
                    .capture_any_mouse_down(move |e, _, _| at.set(e.position))
                    .child(
                        DataTable::new(table)
                            .small()
                            .stripe(true)
                            .bordered(false)
                            .header_row_height(rems(2.5).to_pixels(theme.font_size))
                            .accessibility_label("Query results"),
                    )
                    .into_any_element()
            }
            OutputBody::Affected(n) => outcome_state(
                AppIcon::Success,
                theme.success,
                SharedString::from(format!(
                    "{} {}. It returned no rows.",
                    messages::verb(&output.sql),
                    if *n == 0 { "completed".to_string() } else { format!("affected {} row{}", fmt::count(*n), if *n == 1 { "" } else { "s" }) },
                )),
                cx,
            )
            .into_any_element(),
            OutputBody::Error => {
                outcome_state(AppIcon::Error, theme.danger, "The statement failed. The error is in Messages.", cx)
                    .into_any_element()
            }
            OutputBody::Pending => empty_state("Waiting for the server…", cx).into_any_element(),
        }
    }

    /// A fresh tab's output: what to do next, each with its shortcut, as the
    /// Claude desktop app lists its panes.
    fn render_start_commands(&self, cx: &mut Context<Self>) -> impl IntoElement {
        struct Entry {
            id: &'static str,
            icon: AppIcon,
            label: &'static str,
            action: Box<dyn gpui_kit::Action>,
            context: Option<&'static str>,
        }
        let entries = [
            Entry { id: "start-run", icon: AppIcon::Run, label: "Run a statement", action: Box::new(RunStatement), context: Some(QUERY_CONTEXT) },
            Entry { id: "start-palette", icon: AppIcon::Search, label: "Open a table or command", action: Box::new(OpenPalette), context: None },
            Entry { id: "start-history", icon: AppIcon::History, label: "Query history", action: Box::new(ShowHistory), context: None },
            Entry { id: "start-explain", icon: AppIcon::Explain, label: "Explain a statement", action: Box::new(ExplainStatement), context: Some(QUERY_CONTEXT) },
            Entry { id: "start-connection", icon: AppIcon::Add, label: "New connection", action: Box::new(NewConnection), context: None },
        ];
        let focus = self.editor.focus_handle(cx);
        let muted = cx.theme().muted_foreground;
        div().id("start-commands").size_full().overflow_y_scroll().child(
            v_flex().min_h_full().items_center().justify_center().py_4().child(
                v_flex().w(rems(25.)).gap_0p5().children(entries.into_iter().map(|entry| {
                    let action = entry.action.boxed_clone();
                    let focus = focus.clone();
                    Button::new(entry.id)
                        .ghost()
                        .w_full()
                        .h(rems(2.125))
                        .justify_start()
                        .icon(Icon::new(entry.icon).text_color(muted))
                        .label(entry.label)
                        .child(div().flex_1())
                        .child(div().text_xs().text_color(muted).child(Shortcut::new(entry.action, entry.context).plain()))
                        // From the editor, so query commands reach this tab and
                        // the rest bubble up to the window.
                        .on_click(move |_, window, cx| {
                            focus.focus(window, cx);
                            focus.dispatch_action(action.as_ref(), window, cx);
                        })
                })),
            ),
        )
    }

    /// How each statement of the last run came out.
    fn step_marks(&self, cx: &App) -> Vec<StepMark> {
        self.outputs.iter().map(|o| step_mark(o, cx)).collect()
    }

    /// "✓ Ran 3 statements · 1 warning ›" between the output's tab row and the
    /// grid, after a run of several statements or one that warned. It opens to
    /// one line per statement; picking one shows its result.
    fn render_status_row(&self, cx: &mut Context<Self>) -> Option<gpui_kit::AnyElement> {
        if self.running.is_some() || self.output_kind != OutputKind::Results {
            return None;
        }
        let marks = self.step_marks(cx);
        let tally = RunTally::new(&marks, self.run_total);
        if !tally.is_worth_showing() {
            return None;
        }
        let theme = cx.theme().clone();
        let open = self.steps_open;
        let (icon, color) = if tally.failed() > 0 { (AppIcon::Error, theme.danger) } else { (AppIcon::Success, theme.success) };
        let separator = || div().text_color(theme.muted_foreground).child("·");
        let row = h_flex()
            .id("run-status")
            .flex_none()
            .w_full()
            .h(rems(1.75))
            .px_3()
            .gap_1p5()
            .items_center()
            .text_xs()
            .text_color(theme.muted_foreground)
            .border_b_1()
            .border_color(if open { theme.transparent } else { theme.border })
            .when(open, |row| row.bg(theme.title_bar))
            .hover(|style| style.bg(theme.accent))
            .active(|style| style.bg(theme.secondary_active))
            .cursor_default()
            .child(Icon::new(icon).xsmall().text_color(color))
            .child(tally.headline())
            .when_some(tally.failed_label(), |row, text| row.child(separator()).child(div().text_color(theme.danger).child(text)))
            .when_some(tally.warnings_label(), |row, text| row.child(separator()).child(div().text_color(theme.warning).child(text)))
            .child(Icon::new(if open { IconName::ChevronDown } else { IconName::ChevronRight }).xsmall())
            .on_click(cx.listener(|this, _, _, cx| {
                this.steps_open = !this.steps_open;
                cx.notify();
            }));
        let steps = open.then(|| {
            v_flex()
                .flex_none()
                .pt_1()
                .pb_1p5()
                .bg(theme.title_bar)
                .border_b_1()
                .border_color(theme.border)
                .children(self.outputs.iter().zip(marks.iter()).enumerate().map(|(ix, (output, mark))| {
                    let (icon, color) = match mark {
                        StepMark::Ok => (AppIcon::Success, theme.success),
                        StepMark::Warning => (AppIcon::Warning, theme.warning),
                        StepMark::Failed => (AppIcon::Error, theme.danger),
                        StepMark::Pending => (AppIcon::Info, theme.muted_foreground),
                    };
                    let selected = ix == self.selected_output;
                    h_flex()
                        .id(("run-step", ix))
                        .h(rems(1.625))
                        .pl(rems(0.875))
                        .pr_3()
                        .gap_2p5()
                        .items_center()
                        .text_xs()
                        .when(selected, |row| row.bg(theme.muted))
                        .hover(|style| style.bg(theme.accent))
                        .cursor_default()
                        .child(Icon::new(icon).xsmall().flex_none().text_color(color))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_family(theme.mono_font_family.clone())
                                .child(SharedString::from(single_line(&output.sql, 200))),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_color(if *mark == StepMark::Ok { theme.muted_foreground } else { color })
                                .child(SharedString::from(step_result(output, cx))),
                        )
                        .child(
                            div()
                                .flex_none()
                                .w(rems(4.))
                                .text_right()
                                .text_color(theme.muted_foreground)
                                .child(SharedString::from(fmt::duration(output.elapsed))),
                        )
                        .on_click(cx.listener(move |this, _, window, cx| this.select_output(ix, window, cx)))
                }))
                .child(
                    div()
                        .pt_1()
                        .pl(rems(2.375))
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child(SharedString::from(format!(
                            "{} and what the server said about them are in Messages.",
                            if self.outputs.len() == 1 { "The statement".to_string() } else { format!("All {} statements", self.outputs.len()) }
                        ))),
                )
        });
        Some(v_flex().flex_none().child(row).children(steps).into_any_element())
    }

    fn render_messages(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        if self.messages.is_empty() {
            return empty_state("Each statement you run reports its outcome here.", cx).into_any_element();
        }
        v_flex()
            .id("messages")
            .size_full()
            .overflow_y_scroll()
            .px_4()
            .py_3()
            .gap_3()
            .text_sm()
            .children(self.messages.iter().enumerate().map(|(i, m)| {
                let (icon, color) = match m.tone {
                    Tone::Success => (AppIcon::Success, theme.success),
                    Tone::Error => (AppIcon::Error, theme.danger),
                    Tone::Info => (AppIcon::Info, theme.muted_foreground),
                };
                h_flex()
                    .id(("message", i))
                    .items_start()
                    .gap_3()
                    .child(div().pt_0p5().text_color(color).child(Icon::new(icon).small()))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(SelectableText::new(("message-title", i), SharedString::from(m.title.clone()))),
                            )
                            .children(m.body.as_ref().map(|body| {
                                div()
                                    .font_family(theme.mono_font_family.clone())
                                    .text_xs()
                                    .text_color(if m.tone == Tone::Error { theme.foreground } else { theme.muted_foreground })
                                    .child(SelectableText::new(("message-body", i), SharedString::from(body.clone())))
                            })),
                    )
                    .when(m.session_lost, |row| {
                        let busy = self.reconnecting.is_some();
                        row.child(
                            h_flex()
                                .flex_none()
                                .gap_2()
                                .child(
                                    Button::new(("reconnect-run", i))
                                        .small()
                                        .primary()
                                        .label("Reconnect and run again")
                                        .disabled(busy)
                                        .on_click(cx.listener(|this, _, window, cx| this.reconnect(true, window, cx))),
                                )
                                .child(
                                    Button::new(("reconnect", i))
                                        .small()
                                        .outline()
                                        .label("Reconnect")
                                        .disabled(busy)
                                        .on_click(cx.listener(|this, _, window, cx| this.reconnect(false, window, cx))),
                                ),
                        )
                    })
                    .children((m.tone == Tone::Error).then(|| {
                        let text = match &m.body {
                            Some(body) => format!("{}\n{body}", m.title),
                            None => m.title.clone(),
                        };
                        Clipboard::new(("copy-message", i)).value(SharedString::from(text)).accessibility_label("Copy message")
                    }))
                    .child(
                        div()
                            .flex_none()
                            .font_family(theme.mono_font_family.clone())
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(SharedString::from(m.at.format("%H:%M:%S").to_string())),
                    )
            }))
            .into_any_element()
    }
}

/// Where an export goes when no save dialog can be shown: `Downloads` in the
/// home folder when it exists, else the home folder, never over a file.
fn fallback_export_path(home: &std::path::Path, name: &str) -> PathBuf {
    let downloads = home.join("Downloads");
    let dir = if downloads.is_dir() { downloads } else { home.to_path_buf() };
    let path = dir.join(name);
    if !path.exists() {
        return path;
    }
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
    (2..)
        .map(|n| dir.join(if ext.is_empty() { format!("{stem} ({n})") } else { format!("{stem} ({n}).{ext}") }))
        .find(|p| !p.exists())
        .unwrap_or(path)
}

/// A file name from a tab title: characters file systems reject become "-".
fn file_stem(title: &str) -> String {
    let stem: String = title
        .chars()
        .map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() { '-' } else { c })
        .collect();
    let stem = stem.trim().trim_matches('.').to_string();
    if stem.is_empty() { "results".into() } else { stem }
}

/// "12.4 ms" → ("12.4", "ms").
fn split_duration(s: &str) -> (String, &'static str) {
    for unit in ["ms", "min", "s", "h"] {
        if let Some(v) = s.strip_suffix(unit).map(str::trim_end)
            && !v.contains(' ')
        {
            let unit = match unit {
                "ms" => "ms",
                "min" => "min",
                "s" => "s",
                _ => "h",
            };
            return (v.to_string(), unit);
        }
    }
    (s.to_string(), "")
}

fn single_line(s: &str, max: usize) -> String {
    let joined = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if joined.chars().count() > max {
        let mut t: String = joined.chars().take(max - 1).collect();
        t.push('…');
        t
    } else {
        joined
    }
}

fn output_summary(o: &StatementOutput, cx: &App) -> String {
    let what = match &o.body {
        OutputBody::Rows(t) => {
            let n = t.read(cx).delegate().row_count();
            format!("{} row{}", fmt::count(n as u64), if n == 1 { "" } else { "s" })
        }
        OutputBody::Affected(n) => format!("{} affected", fmt::count(*n)),
        OutputBody::Error => "failed".into(),
        OutputBody::Pending => "running".into(),
    };
    format!("{} · {what}", single_line(&o.sql, 60))
}

fn step_mark(output: &StatementOutput, cx: &App) -> StepMark {
    match &output.body {
        OutputBody::Rows(t) if t.read(cx).delegate().truncated() => StepMark::Warning,
        OutputBody::Rows(_) | OutputBody::Affected(_) => StepMark::Ok,
        OutputBody::Error => StepMark::Failed,
        OutputBody::Pending => StepMark::Pending,
    }
}

/// "20 rows", "1 row affected", "1,000 rows · stopped at the limit", "failed".
fn step_result(output: &StatementOutput, cx: &App) -> String {
    match &output.body {
        OutputBody::Rows(t) => {
            let grid = t.read(cx).delegate();
            let n = grid.row_count();
            let rows = format!("{} row{}", fmt::count(n as u64), if n == 1 { "" } else { "s" });
            if grid.truncated() { format!("{rows} · stopped at the row limit") } else { rows }
        }
        OutputBody::Affected(n) => format!("{} row{} affected", fmt::count(*n), if *n == 1 { "" } else { "s" }),
        OutputBody::Error => "failed".into(),
        OutputBody::Pending => "no answer".into(),
    }
}

fn empty_state(content: impl IntoElement, cx: &App) -> impl IntoElement {
    h_flex()
        .size_full()
        .justify_center()
        .px_4()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(content)
}

/// What a statement without a grid came to: its status icon, then the sentence.
fn outcome_state(icon: AppIcon, color: Hsla, content: impl IntoElement, cx: &App) -> impl IntoElement {
    h_flex()
        .size_full()
        .justify_center()
        .gap_2()
        .px_4()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(Icon::new(icon).small().flex_none().text_color(color))
        .child(content)
}

impl Focusable for QueryTab {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.editor.focus_handle(cx)
    }
}

impl Render for QueryTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Safety net for the focus listener: a completion list never stays
        // open while focus is elsewhere (a dialog, the palette, a sheet).
        if self.editor.read(cx).completion_menu_state().open
            && !self.editor.focus_handle(cx).contains_focused(window, cx)
        {
            cx.defer_in(window, |this, _, cx| this.dismiss_completions(cx));
        }
        let theme = cx.theme().clone();
        let rem = window.rem_size();
        let output = match self.output_kind {
            OutputKind::Results => self.render_results(cx).into_any_element(),
            OutputKind::Messages => self.render_messages(cx).into_any_element(),
            OutputKind::Activity => self.activity.clone().into_any_element(),
            OutputKind::Plan => match &self.plan {
                Some(plan) if plan.show_raw => div()
                    .id("plan-raw")
                    .size_full()
                    .overflow_scroll()
                    .px_4()
                    .py_3()
                    .font_family(theme.mono_font_family.clone())
                    .text_xs()
                    .child(SelectableText::new("plan-raw-text", plan.raw.clone()))
                    .into_any_element(),
                Some(plan) => DataTable::new(&plan.table)
                    .small()
                    .stripe(true)
                    .bordered(false)
                    .accessibility_label("Execution plan")
                    .into_any_element(),
                None => empty_state("Explain a statement to see its plan here.", cx).into_any_element(),
            },
        };
        let running = self.running.is_some();
        let panel = self.panel;
        let status_row = self.render_status_row(cx);
        let lower = v_flex()
            .size_full()
            .bg(theme.background)
            .child(self.render_output_bar(window, cx))
            .when(panel != PanelSize::Collapsed, |this| {
                this.child(
                    v_flex()
                        .relative()
                        .flex_1()
                        .min_h_0()
                        .border_t_1()
                        .border_color(theme.border)
                        .children(status_row)
                        .child(div().flex_1().min_h_0().child(output))
                        .when(running, |this| {
                            this.child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .left_0()
                                    .right_0()
                                    .child(Progress::new("run-progress").loading(true).xsmall().accessibility_label("Running")),
                            )
                        }),
                )
            });
        let editor = Editor::new(&self.editor).bordered(false).h(relative(1.));
        let layout = PaneLayout::global(cx);
        let dock = layout.output_dock();
        let editor_height = layout.editor_height().unwrap_or(rems(15.5).to_pixels(rem));
        let output_width = layout.output_width().unwrap_or(rems(32.5).to_pixels(rem));

        v_flex()
            .key_context(QUERY_CONTEXT)
            .on_action(cx.listener(Self::on_run_statement))
            .on_action(cx.listener(Self::on_run_script))
            .on_action(cx.listener(Self::on_cancel))
            .on_action(cx.listener(Self::on_explain))
            .on_action(cx.listener(Self::on_explain_analyze))
            .on_action(cx.listener(|this, _: &FormatSql, window, cx| this.format_sql(window, cx)))
            .size_full()
            .bg(theme.background)
            .map(|this| match (panel, dock) {
                (PanelSize::Normal, OutputDock::Bottom) => this.child(
                    v_resizable("query-split")
                        .on_resize(|state, _, cx| {
                            if let Some(height) = state.read(cx).sizes().first().copied() {
                                PaneLayout::update(cx, |layout| layout.set_editor_height(height));
                            }
                        })
                        .child(
                            resizable_panel()
                                .size(editor_height)
                                .size_range(rems(4.).to_pixels(rem)..Pixels::MAX)
                                .child(editor),
                        )
                        .child(resizable_panel().size_range(rems(6.).to_pixels(rem)..Pixels::MAX).child(lower)),
                ),
                // Beside the editor: the output keeps its width as the window resizes.
                (PanelSize::Normal, OutputDock::Right) => this.child(
                    h_resizable("query-split-right")
                        .on_resize(|state, _, cx| {
                            if let Some(width) = state.read(cx).sizes().get(1).copied() {
                                PaneLayout::update(cx, |layout| layout.set_output_width(width));
                            }
                        })
                        .child(resizable_panel().size_range(rems(12.).to_pixels(rem)..Pixels::MAX).child(editor))
                        .child(
                            resizable_panel()
                                .size(output_width)
                                .size_range(rems(16.).to_pixels(rem)..Pixels::MAX)
                                .fixed()
                                .child(lower),
                        ),
                ),
                // The output takes the whole tab; the editor waits behind it.
                (PanelSize::Maximized, _) => this.child(div().flex_1().min_h_0().child(lower)),
                // Only the panel's tab row stays, docked at the bottom.
                (PanelSize::Collapsed, _) => this
                    .child(div().flex_1().min_h_0().child(editor))
                    .child(div().flex_none().child(lower)),
            })
            .children(self.context_menu.as_ref().map(|m| {
                deferred(anchored().position(m.position).child(m.menu.clone())).with_priority(1)
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_split_into_figure_and_unit() {
        assert_eq!(split_duration("12.4 ms"), ("12.4".to_string(), "ms"));
        assert_eq!(split_duration("1.82 s"), ("1.82".to_string(), "s"));
        assert_eq!(split_duration("2 min 05 s"), ("2 min 05 s".to_string(), ""));
    }

    #[test]
    fn file_stems_are_safe() {
        assert_eq!(file_stem("public.customers"), "public.customers");
        assert_eq!(file_stem("a/b: c?"), "a-b- c-");
        assert_eq!(file_stem("  "), "results");
    }

    #[test]
    fn summaries_fold_whitespace() {
        assert_eq!(single_line("SELECT *\n  FROM t", 100), "SELECT * FROM t");
        assert_eq!(single_line("abcdef", 4), "abc…");
    }
}
