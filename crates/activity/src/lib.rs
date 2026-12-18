//! The Activity view: every statement Jnana sent to a server, by you or by
//! Jnana itself (decision D5), one row per query, newest first (phase 12,
//! board Activity).
//!
//! Each row is the shared query row: the query's name over its SQL, the
//! tables it reads, a strip of its runs, what the last run returned and
//! when. Jnana's own reads fold into one row unless "Show Jnana's reads" is
//! on. The selected row opens to its full SQL with its timing, its last
//! failure, and Open and Run it. Right-click or ⋯ copies.
//!
//! It reads the [`StatementLog`] by cursor: on [`LogEvent::Appended`] it
//! reads only what it has not seen, and only when it has been painted since
//! its last read; a view nobody shows reads when it is next drawn. The
//! switch and the filter regroup what it holds, without a new read.

use std::collections::VecDeque;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, DismissEvent, Entity, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    ListAlignment, ListState, MouseButton, ParentElement as _, Pixels, Point, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, div, list, prelude::FluentBuilder as _, px, rems,
};
use jnana_connections::{LogEvent, StatementLog};
use jnana_db::{ActivityEntry, Lane, Origin};
use jnana_ui::actions::{CopyCell, CopyRow, RESULTS_CONTEXT};
use jnana_ui::system::{ActivityRunRow, NoteTone};
use jnana_ui::{AppIcon, AppPrefs, QueryRow};
use uuid::Uuid;

pub mod groups;
pub mod runs;

use groups::Row;
use runs::{ActivityRuns, RunGroup};

/// Entries a view keeps (the ring's capacity).
const KEPT: usize = 5_000;

/// How Jnana's own note on a row is drawn. Two enums on purpose: the db's
/// says *what happened* to the statement, the library's says *how it reads*
/// (icon and colour). Exhaustive with no catch-all, so a tone added to the
/// db forces a decision here instead of quietly drawing as news.
fn note_tone(tone: jnana_db::NoteTone) -> NoteTone {
    match tone {
        // A setting drifted: the user should know, and may want to put it back.
        jnana_db::NoteTone::Warning => NoteTone::Warning,
        // The session dropped mid-statement: nobody knows if it ran.
        jnana_db::NoteTone::Unknown => NoteTone::Warning,
        // Undone with its transaction: news, no fault.
        jnana_db::NoteTone::Muted => NoteTone::Info,
    }
}

/// What the server said while a statement ran, one line each, verbatim:
/// "NOTICE: …" (PostgreSQL), "Warning (Code 1365): …" (MariaDB, already
/// labelled), DBMS_OUTPUT lines as they are (Oracle); DETAIL and HINT on
/// their own lines.
pub fn notice_lines(e: &ActivityEntry) -> Vec<String> {
    let mut out = Vec::new();
    for n in &e.notices {
        if n.severity == "OUTPUT" {
            out.push(n.message.clone());
            continue;
        }
        if n.message.starts_with(n.severity) {
            out.push(n.message.clone());
        } else {
            out.push(format!("{}: {}", n.severity, n.message));
        }
        out.extend(n.detail.iter().map(|d| format!("DETAIL: {d}")));
        out.extend(n.hint.iter().map(|h| format!("HINT: {h}")));
    }
    out
}

/// The server's own words about a statement that **failed**: the error
/// exactly as it arrived, one line each (QA 24, board `q23-run-failed`).
///
/// The error text lives in [`ActivityEntry::status`]'s `Err`, never in
/// `notices`, so before this nothing drew it in full — the status column
/// truncated it and a tooltip took only its first paragraph, which is how
/// LINE, the caret and HINT disappeared. After Messages went, that left the
/// full text with no home at all.
///
/// Only an error the engine's own parser recognises as one of its own is
/// returned, so a driver or transport failure is never drawn in the
/// server's voice: [`jnana_db::error::DbError::parse`] yields a `code` for a
/// real SQL error (PostgreSQL's and MySQL's SQLSTATE, Oracle's `ORA-…`) and
/// none for anything else. The text is returned **raw**, not through that
/// parser, so nothing of what the server said is dropped on the way.
///
/// `LINE n:` and the caret are not the server's words at all: PostgreSQL
/// sends a position, and psql draws the excerpt from it. So does the
/// terminal, and so does this, through the terminal's own renderer
/// ([`jnana_db::error_excerpt`]) — the two draw the same thing because they
/// are the same code. **Only** when the server sent a position
/// ([`ActivityEntry::error_position`]): never a caret guessed from a name
/// quoted in the message. MySQL sends no position, and Jnana's Oracle
/// driver keeps none, so those rows are their text alone.
///
/// The order is psql's, which board `q23-run-failed` shows: the message,
/// then the excerpt pointing into it, then DETAIL and HINT. The server
/// sends all three as one text, so the excerpt goes in after its first
/// line rather than at the end (QA 24d).
pub fn error_lines(e: &ActivityEntry) -> Vec<String> {
    let (Err(text), Some(engine)) = (&e.status, e.engine) else { return Vec::new() };
    if jnana_db::error::DbError::parse(engine, text).code.is_none() {
        return Vec::new();
    }
    let mut out: Vec<String> = text.trim().lines().map(|l| l.trim_end().to_string()).collect();
    if let Some(p) = e.error_position {
        let at = out.len().min(1);
        out.splice(at..at, jnana_db::error_excerpt(&e.sql, p));
    }
    out
}

/// Open (the row's Open): the shell goes to the query where it lives, its
/// tab or its file at the line; a query with neither opens in a new tab.
/// With `run`, it runs there too (Run it).
#[derive(Clone, PartialEq, Debug, gpui_kit::Action)]
#[action(namespace = jnana_activity, no_json)]
pub struct OpenActivityQuery {
    pub connection: Option<Uuid>,
    pub sql: String,
    pub name: Option<String>,
    pub run: bool,
}

pub struct ActivityView {
    /// Everything read so far, newest first (at most [`KEPT`]).
    all: VecDeque<ActivityEntry>,
    /// The rows shown: grouped and filtered from `all`.
    rows: Vec<Row>,
    /// The selected row, by its key (stable across reads).
    selected: Option<String>,
    filter: Entity<InputState>,
    list: ListState,
    focus_handle: FocusHandle,
    /// The last sequence number read.
    cursor: u64,
    /// Drawn since the last read: an append reads at once.
    painted: bool,
    /// An append arrived while not drawn: read when next drawn.
    behind: bool,
    /// Reads done (the headless tests' probe).
    reads: usize,
    /// The row menu shown, where it was asked for.
    menu: Option<(Entity<PopupMenu>, Point<Pixels>, Subscription)>,
    /// Code runs whose every step shows (their "Show N more" was clicked).
    unfolded: std::collections::HashSet<jnana_db::CodeRunId>,
    /// A tab's own Activity (phase 22, the docked panel): only what this
    /// accepts is kept. `None`: everything.
    scope: Option<ActivityScope>,
    /// How the transaction a row ran in ended, if the tab that owns this
    /// view saw it end (phase 23): its writes are then marked "· rolled
    /// back", or "· committed". `None`: no owner is watching transactions,
    /// which is ⌘J's global Activity — it shows no marks, because
    /// `Transactions` lives in `jnana-query`, which this crate must not
    /// depend on. Recorded as a follow-up, not a bug to work around here.
    ended: Option<ActivityEnded>,
    _subscriptions: Vec<Subscription>,
}

/// Which entries a scoped view keeps (a table tab's sessions).
pub type ActivityScope = std::rc::Rc<dyn Fn(&ActivityEntry) -> bool>;

/// How a row's transaction ended, as the panel's owner knows it (phase 23).
/// The same type the shell passes through `jnana_ui::panes`.
pub type ActivityEnded = jnana_ui::panes::ActivityEnded;

impl ActivityView {
    /// A view of what `scope` accepts only: a tab's own Activity.
    pub fn scoped(scope: ActivityScope, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut this = Self::new(window, cx);
        this.scope = Some(scope);
        this.all.retain(|e| this.scope.as_ref().is_none_or(|s| s(e)));
        this.refilter(cx);
        this
    }

    /// Tells the view how to learn a transaction's fate (phase 23). The tab
    /// that owns the panel supplies it; it is read while drawing, so the
    /// tab's transaction row and its statements' marks come from one fact.
    pub fn with_ended(mut self, ended: Option<ActivityEnded>) -> Self {
        self.ended = ended;
        self
    }

    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter by name, table or SQL"));
        let log = StatementLog::global(cx);
        let subscriptions = vec![
            cx.subscribe(&log, |this, _, event, cx| match event {
                LogEvent::Appended { .. } => {
                    // A scoped view (a table tab's) reads at once even while
                    // not drawn: its count is the tab's Activity badge, and a
                    // run that happened must be counted (QA 8).
                    if this.painted || this.scope.is_some() {
                        this.read_new(cx);
                    } else {
                        this.behind = true;
                    }
                }
                LogEvent::Cleared => this.clear(cx),
            }),
            // Regrouped locally: no new read.
            cx.observe_global::<AppPrefs>(|this, cx| this.refilter(cx)),
            // A run's reason, outcome and answer, as the app tells them.
            cx.observe_global::<ActivityRuns>(|this, cx| {
                this.list.reset(this.rows.len());
                cx.notify();
            }),
            cx.subscribe(&filter, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.refilter(cx);
                }
            }),
        ];
        let mut this = Self {
            all: VecDeque::new(),
            rows: Vec::new(),
            selected: None,
            filter,
            list: ListState::new(0, ListAlignment::Top, px(200.)),
            focus_handle: cx.focus_handle(),
            cursor: 0,
            painted: false,
            behind: false,
            reads: 0,
            menu: None,
            unfolded: Default::default(),
            scope: None,
            ended: None,
            _subscriptions: subscriptions,
        };
        this.read_new(cx);
        this
    }

    /// Entries the log holds that this view shows (the Activity tab's
    /// badge): from the log's counts, so a pane not drawn yet counts too.
    pub fn logged_count(cx: &App) -> usize {
        let (user, all) = StatementLog::global(cx).read(cx).counts();
        if AppPrefs::global(cx).is_show_internal() { all } else { user }
    }

    /// Statements shown, folded or not (Jnana's hidden reads not counted).
    pub fn count(&self, _: &App) -> usize {
        self.rows.iter().filter(|r| matches!(r, Row::Query(_) | Row::Run(_))).map(|r| r.entries().len()).sum()
    }

    /// The rows shown (test support).
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// Reads done so far (test support).
    pub fn reads(&self) -> usize {
        self.reads
    }

    /// Reads what the log holds after the cursor.
    fn read_new(&mut self, cx: &mut Context<Self>) {
        self.painted = false;
        self.behind = false;
        self.reads += 1;
        let log = StatementLog::global(cx);
        loop {
            // The ring dropped entries this view never read: no marker (C7).
            let page = log.read(cx).read(self.cursor, KEPT);
            let n = page.entries.len();
            self.cursor = page.entries.last().map_or(page.last_seq.max(self.cursor), |e| e.seq);
            for e in page.entries {
                if self.scope.as_ref().is_none_or(|s| s(&e)) {
                    self.all.push_front(e);
                }
            }
            if n < KEPT {
                break;
            }
        }
        self.all.truncate(KEPT);
        self.refilter(cx);
    }

    /// The log was cleared: drop what the view holds. The cursor stays: a
    /// statement logged right after the clear has a later sequence number,
    /// so the next read still finds it.
    fn clear(&mut self, cx: &mut Context<Self>) {
        self.all.clear();
        self.refilter(cx);
    }

    fn refilter(&mut self, cx: &mut Context<Self>) {
        let show_internal = AppPrefs::global(cx).is_show_internal();
        let filter = self.filter.read(cx).value().to_string();
        let entries: Vec<ActivityEntry> = self.all.iter().cloned().collect();
        // A tab's own Activity lists statements only: no code-run rows.
        self.rows = groups::build_with(&entries, show_internal, &filter, self.scope.is_none());
        if self.selected.as_ref().is_some_and(|k| !self.rows.iter().any(|r| &r.key() == k)) {
            self.selected = None;
        }
        self.list.reset(self.rows.len());
        cx.notify();
    }

    fn selected_row(&self) -> Option<&Row> {
        let key = self.selected.as_ref()?;
        self.rows.iter().find(|r| &r.key() == key)
    }

    /// Selects row `ix`; a second click on it closes it.
    pub fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(key) = self.rows.get(ix).map(Row::key) else { return };
        self.selected = if self.selected.as_ref() == Some(&key) { None } else { Some(key) };
        // The row's height changed.
        self.list.reset(self.rows.len());
        cx.notify();
    }

    fn toggle_internal(&mut self, on: bool, cx: &mut Context<Self>) {
        AppPrefs::update(cx, |p| p.show_internal_activity = on);
    }

    /// The row's menu: Copy SQL, Copy row, and Copy as literal SQL when the
    /// statement has bound values.
    fn open_row_menu(&mut self, ix: usize, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(ix) else { return };
        let latest = row.latest().clone();
        let menu = PopupMenu::build(window, cx, move |menu, _, _| row_menu(menu, &latest));
        menu.focus_handle(cx).focus(window, cx);
        let subscription = cx.subscribe_in(&menu, window, |this, _, _: &DismissEvent, _, cx| {
            this.menu = None;
            cx.notify();
        });
        self.menu = Some((menu, at, subscription));
        cx.notify();
    }

    /// Whether the row menu is open (test support).
    pub fn row_menu_open(&self) -> bool {
        self.menu.is_some()
    }

    /// ⌘C: the selected query's SQL as it was sent.
    fn copy_cell(&mut self, _: &CopyCell, _: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.selected_row() else { return };
        cx.write_to_clipboard(ClipboardItem::new_string(row.latest().copied_sql()));
    }

    /// ⇧⌘C on a row: its newest statement's time, origin, connection,
    /// pid, SQL, duration and result, tab-separated.
    fn copy_row(&mut self, _: &CopyRow, _: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.selected_row() else { return };
        cx.write_to_clipboard(ClipboardItem::new_string(row_text(row.latest())));
    }

    fn open(&mut self, run: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Row::Query(g)) = self.selected_row() else { return };
        let e = g.latest();
        let action = OpenActivityQuery { connection: e.connection_id, sql: e.sql.clone(), name: g.name().map(str::to_string), run };
        window.dispatch_action(Box::new(action), cx);
    }

    fn render_row(&mut self, ix: usize, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = self.rows.get(ix).cloned() else { return div().into_any_element() };
        let selected = self.selected.as_deref() == Some(row.key().as_str());
        if let Row::Run(run) = &row {
            return self.render_run(ix, run, selected, cx);
        }
        let theme = cx.theme().clone();
        let latest = row.latest().clone();
        let query = match &row {
            Row::Query(g) => {
                let tag = g.agent().map(|a| SharedString::from(format!("by {a}")));
                QueryRow::new(("activity-query", ix), latest.sql.clone())
                    .name(g.heading().map(SharedString::from))
                    .tag(tag)
                    .engine(latest.engine)
                    .place(groups::tables_label(&latest.sql).map(SharedString::from))
                    .mark(Some(g.mark()))
                    .runs(g.ticks())
                    .runs_label(g.runs_label().map(SharedString::from))
                    .meta(vec![SharedString::from(groups::result_label(&latest))])
                    // The cell wraps to two lines; the whole outcome on hover (QA TT25).
                    .meta_tooltip(Some(SharedString::from(groups::result_full(&latest))))
                    .time(Some(SharedString::from(latest.at.format("%H:%M").to_string())))
                    .failed(groups::failed(&latest))
                    .selected(selected)
                    .columns(true)
            }
            Row::JnanaReads(entries) => QueryRow::new(("activity-query", ix), latest.sql.clone())
                .name(Some(groups::Own::heading_for(&latest).into()))
                .engine(latest.engine)
                .place(Some(SharedString::from(latest.connection.clone())))
                .runs(groups::ticks(entries))
                .runs_label(Some(SharedString::from(entries.len().to_string())))
                .meta(vec!["hidden".into()])
                .time(Some(SharedString::from(latest.at.format("%H:%M").to_string())))
                .selected(selected)
                .columns(true),
            Row::Run(_) => unreachable!("drawn by render_run"),
        };
        let details = match (&row, selected) {
            (Row::Query(g), true) => Some(self.render_details(g, cx)),
            (Row::JnanaReads(_), true) => Some(
                h_flex()
                    .pl(rems(2.4))
                    .pb_2()
                    .gap_2()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("Statements Jnana runs for itself: the catalog for the sidebar and completion.")
                    .child(
                        Button::new("activity-show-reads")
                            .link()
                            .xsmall()
                            .label("Show Jnana’s reads")
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_internal(true, cx))),
                    )
                    .into_any_element(),
            ),
            _ => None,
        };
        // What the server said while it ran, under its row (phase 22: a
        // table tab has no Messages; phase 23: nor does a query tab, so
        // notices are read here). The shared row folds them.
        // Notices came while it ran; the error ended it, so it reads last —
        // the order the server said them in.
        let server: Vec<SharedString> =
            notice_lines(&latest).into_iter().chain(error_lines(&latest)).map(SharedString::from).collect();
        let menu = cx.entity().downgrade();
        let mut row = ActivityRunRow::new(ix, query).server(server);
        // Jnana's own line about the statement, in sans under the server's
        // mono (phase 23): why its session was lost, what a setting drifted.
        if let Some((tone, text)) = &latest.note {
            row = row.note(note_tone(*tone), text.clone());
        }
        // The transaction this statement ran in has ended: its facts carry
        // "· rolled back" so a row that reads "41 updated" cannot go on
        // looking like a success the server has since undone (phase 23).
        // Matched by the entry's own transaction, never by its SQL or time.
        //
        // Except where the statement's own outcome is unknown. The link
        // dropped while it ran, so nobody knows whether it took effect — and
        // a mark saying "rolled back" or "committed" would answer, in one
        // word, the question the note beside it says cannot be answered. An
        // unknown outcome wins: no mark, and the note stands.
        let unknown = matches!(latest.note, Some((jnana_db::NoteTone::Unknown, _)));
        if let Some(ending) = self.ended.as_ref().and_then(|f| f(&latest)).filter(|_| !unknown) {
            row = row.ended(ending);
        }
        row.selected(selected)
            .details(details)
            .on_select(cx.listener(move |this, _, _, cx| this.select(ix, cx)))
            .on_menu(move |at, window, cx| {
                _ = menu.update(cx, |this, cx| this.open_row_menu(ix, at, window, cx));
            })
            .into_any_element()
    }

    /// A code run's row (17e, board "Activity tab with code runs"): its
    /// head (RunMark in its outcome's tone, reason, "code run c4 · 8
    /// steps", outcome); selected, its steps on the run's line, folded to
    /// the last five past ten, then its facts and what the agent was told.
    fn render_run(&mut self, ix: usize, run: &RunGroup, selected: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let summary = ActivityRuns::get(cx, run.run);
        let s = summary.as_ref();
        let (outcome, tone) = run.outcome(s);
        let live = run.live(s);
        let agent = run.agent(s);
        let key = run.run.to_string();
        let head = div()
            .id(("activity-run-head", ix))
            .w_full()
            .py_1()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.select(ix, cx)))
            .child(
                jnana_ui::RunHead::new(format!("activity-run-{key}"), run.reason(s), tone)
                    .ended(!live)
                    .meta(format!("{agent} · {}", run.meta(s)))
                    .outcome(outcome)
                    .time(run.latest().at.format("%H:%M").to_string())
                    .selected(selected),
            );
        let body = selected.then(|| {
            let shown = run.shown_steps(self.unfolded.contains(&run.run));
            let count = shown.steps.len();
            let mut list = v_flex().w_full().pb_1();
            if shown.hidden > 0 {
                let id = run.run;
                let n = shown.hidden;
                list = list.child(
                    div().pl(rems(2.4)).py_0p5().child(
                        Button::new(("activity-run-more", ix))
                            .link()
                            .xsmall()
                            .label(format!("Steps 1 to {n} · Show {n} more"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.unfolded.insert(id);
                                this.list.reset(this.rows.len());
                                cx.notify();
                            })),
                    ),
                );
            }
            for (i, step) in shown.steps.iter().enumerate() {
                let e = step.entry;
                let part = if i + 1 == count { jnana_ui::RunPart::Last } else { jnana_ui::RunPart::Step };
                let (icon, step_tone) = if groups::failed(e) {
                    (AppIcon::Error, jnana_ui::Tone::Danger)
                } else if groups::cancelled(e) {
                    (AppIcon::Stop, jnana_ui::Tone::Muted)
                } else {
                    (AppIcon::Success, jnana_ui::Tone::Success)
                };
                let sentence = format!("{} · {}", groups::result_label(e), jnana_db::fmt::duration(e.elapsed));
                // `seq` as well as `step`: a run_file step sends several
                // statements, so `RunGroup::steps()` gives several rows with
                // one `step.step`. Keyed on that alone they shared an
                // element id, and the Labels inside them shared it too,
                // which panicked as a duplicate once the row was expanded
                // with the a11y tree on (QA 24). `seq` is unique per entry.
                let row = jnana_ui::EventRow::new(format!("activity-run-{key}-step-{}-{}", step.step, e.seq), icon, step_tone, "", runs::step_text(e))
                    .step(step.step)
                    .time(e.at.format("%H:%M:%S").to_string())
                    .in_run(part, live)
                    .sentence(sentence)
                    // A failed step's error in the server's own words, by
                    // the same test the query row uses (QA 24, finding 4's
                    // other half): without this the agent's failed
                    // statement could be opened and still showed nothing of
                    // why it failed.
                    .server(notice_lines(e).into_iter().chain(error_lines(e)));
                list = list.child(if runs::step_is_compact(e) { row.compact() } else { row });
            }
            // Its facts and what the agent was told: plain words, the JSON
            // only behind Copy exact answer (17k).
            let mut facts = jnana_ui::FactList::new(format!("activity-run-{key}-facts"));
            for (label, value, tone) in run.facts(s) {
                facts = match tone {
                    Some(tone) => facts.fact_tone(label, value, tone),
                    None => facts.fact(label, value),
                };
            }
            let told = s.and_then(|s| s.told.as_ref()).map(|answer| {
                let caption = if live { format!("What {agent} is told on its next call") } else { jnana_ui::AnswerFacts::caption_for(&agent) };
                jnana_ui::AnswerFacts::new(format!("activity-run-{key}-told"), &agent, answer).caption(caption)
            });
            list.child(
                v_flex()
                    .pl(rems(2.4))
                    .pr_3()
                    .pt_1()
                    .gap_2()
                    .text_xs()
                    .child(
                        h_flex()
                            .gap_1p5()
                            .items_center()
                            .text_color(theme.muted_foreground)
                            .child(jnana_ui::agent_details(format!("activity-run-{key}-agent"), &agent, cx))
                            .child(SharedString::from(format!("· code run {}", run.run))),
                    )
                    .child(facts)
                    .children(told),
            )
        });
        v_flex()
            .id(("activity-row", ix))
            .w_full()
            .border_b_1()
            .border_color(theme.border)
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, e: &gpui_kit::MouseDownEvent, window, cx| this.open_row_menu(ix, e.position, window, cx)),
            )
            .child(head)
            .children(body)
            .into_any_element()
    }

    /// Under the selected query: its timing, its last failure, where it ran,
    /// and Open, Run it (board Activity).
    fn render_details(&self, g: &groups::QueryGroup, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let latest = g.latest();
        let (pid, tag, _) = pid_cell(latest);
        let place = match (pid.is_empty(), tag) {
            (true, _) => latest.connection.clone(),
            (false, Some(tag)) => format!("{} · {pid} {tag}", latest.connection),
            (false, None) => format!("{} · {pid}", latest.connection),
        };
        // Who ran it (17i): its name opens AgentDetails, then its reason.
        let reason = latest.agent.as_ref().map(|a| {
            let name = a.agent_name.as_deref().unwrap_or(&a.name).to_string();
            let details = jnana_ui::agent_details(format!("activity-agent-{}", latest.seq), &name, cx);
            h_flex()
                .gap_1p5()
                .items_center()
                .child(details)
                .children(a.reason.as_ref().map(|r| div().min_w_0().text_color(theme.muted_foreground).child(SharedString::from(r.to_string()))))
        });
        let literal = latest.literal_sql().is_some();
        v_flex()
            .pl(rems(2.4))
            .pr_3()
            .pb_3()
            .gap_1p5()
            .text_xs()
            .child(
                h_flex()
                    .gap_3()
                    .text_color(theme.muted_foreground)
                    .child(SharedString::from(g.timing()))
                    .child(SharedString::from(place)),
            )
            .children(g.failure().map(|(count, line)| {
                h_flex()
                    .gap_1p5()
                    .text_color(theme.danger)
                    .child(Icon::new(AppIcon::Error).xsmall())
                    .child(div().flex_none().child(SharedString::from(count)))
                    .child(div().min_w_0().truncate().child(SharedString::from(line)))
            }))
            .children(reason)
            .when(literal, |this| {
                this.child(div().text_color(theme.muted_foreground).child("Bound values: right-click or ⋯ copies it with them as literals."))
            })
            .child(
                h_flex()
                    .gap_1()
                    .child(Button::new("activity-open").outline().xsmall().label("Open").on_click(cx.listener(|this, _, window, cx| this.open(false, window, cx))))
                    .child(Button::new("activity-run").ghost().xsmall().label("Run it").on_click(cx.listener(|this, _, window, cx| this.open(true, window, cx)))),
            )
            .into_any_element()
    }
}

impl Focusable for ActivityView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for ActivityView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.painted = true;
        if self.behind {
            // Behind since it was last drawn: read now, out of render.
            self.behind = false;
            let me = cx.entity().downgrade();
            cx.defer(move |cx| {
                _ = me.update(cx, |this, cx| this.read_new(cx));
            });
        }
        let theme = cx.theme().clone();
        let empty = self.rows.is_empty();
        let filtered = !self.filter.read(cx).value().trim().is_empty();
        let show_internal = AppPrefs::global(cx).is_show_internal();
        v_flex()
            .id("activity")
            .test_support()
            .key_context(RESULTS_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::copy_cell))
            .on_action(cx.listener(Self::copy_row))
            .size_full()
            .child(
                h_flex()
                    .flex_none()
                    .px_3()
                    .py_1p5()
                    .gap_3()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(div().flex_1().child(Input::new(&self.filter).small().prefix(Icon::new(AppIcon::Search).xsmall().text_color(theme.muted_foreground))))
                    .child(
                        Switch::new("activity-show-internal")
                            .checked(show_internal)
                            .small()
                            .label("Show Jnana’s reads")
                            .on_change(cx.listener(|this, on: &bool, _, cx| this.toggle_internal(*on, cx))),
                    ),
            )
            .map(|this| {
                if empty {
                    let text = if filtered { "No statements match." } else { "Statements you and Jnana send to a server appear here." };
                    this.child(h_flex().flex_1().justify_center().text_sm().text_color(theme.muted_foreground).child(text))
                } else {
                    this.child(list(self.list.clone(), cx.processor(|this, ix: usize, window, cx| this.render_row(ix, window, cx))).flex_1().min_h_0())
                }
            })
            .children(self.menu.as_ref().map(|(menu, at, _)| {
                gpui_kit::deferred(gpui_kit::anchored().position(*at).child(menu.clone())).with_priority(1)
            }))
    }
}

/// The pid of the connection that ran it: "pid 25398", with a tag for the
/// connections outside the pool ("UI", "Cancel") and what that is.
fn pid_cell(e: &ActivityEntry) -> (String, Option<&'static str>, &'static str) {
    let pid = match (&e.pid, e.engine) {
        (Some(pid), Some(engine)) => jnana_connections::session_id_label(engine, pid).to_string(),
        (Some(pid), None) => pid.clone(),
        (None, _) => String::new(),
    };
    match e.lane {
        Some(Lane::Ui) => (pid, Some("UI"), "The app’s own connection for schema browsing and completion"),
        Some(Lane::Cancel) => (pid, Some("Cancel"), "Short connection used only to send a cancel request"),
        _ => (pid, None, "Query connection"),
    }
}

fn origin_label(origin: Origin) -> &'static str {
    match origin {
        Origin::User => "You",
        Origin::Internal => "Jnana",
    }
}

/// A statement as Copy row gives it: time, origin, connection, pid, the SQL
/// as sent, duration and the whole result or error, tab-separated.
fn row_text(e: &ActivityEntry) -> String {
    let pid = match pid_cell(e) {
        (pid, Some(tag), _) => format!("{pid} {tag}"),
        (pid, None, _) => pid,
    };
    // An error without PostgreSQL's "POSITION: n" line (for locating only).
    let result = match &e.status {
        Ok(s) => s.clone(),
        Err(s) => jnana_db::error::without_position(s).into_owned(),
    };
    [
        e.at.format("%H:%M:%S%.3f").to_string(),
        origin_label(e.origin).to_string(),
        e.connection.clone(),
        pid,
        e.copied_sql(),
        jnana_db::fmt::duration(e.elapsed),
        result,
    ]
    .join("\t")
}

/// A row's menu: Copy SQL, Copy row, and Copy as literal SQL when the
/// statement has bound values (C3).
fn row_menu(menu: PopupMenu, e: &ActivityEntry) -> PopupMenu {
    let (sql, row, literal) = (e.copied_sql(), row_text(e), e.literal_sql());
    let menu = menu
        .item(PopupMenuItem::new("Copy SQL").on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(sql.clone()))))
        .item(PopupMenuItem::new("Copy row").on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(row.clone()))));
    match literal {
        Some(literal) => menu.item(PopupMenuItem::new("Copy as literal SQL").on_click(move |_, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(literal.clone()));
        })),
        None => menu,
    }
}

#[cfg(test)]
mod ui_tests;

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{error_lines, note_tone, notice_lines, pid_cell, row_text};
    use jnana_db::{ActivityEntry, Bind, BoundStatement, Engine, Lane, Origin};
    use jnana_ui::system::NoteTone;

    /// What happened to the statement (the db's tone) and how the row reads
    /// (the library's) are different questions, mapped once, here.
    #[test]
    fn jnanas_note_is_drawn_by_what_happened() {
        // A setting drifted: the user may want to put it back.
        assert_eq!(note_tone(jnana_db::NoteTone::Warning), NoteTone::Warning);
        // Nobody knows whether it ran: never quiet news.
        assert_eq!(note_tone(jnana_db::NoteTone::Unknown), NoteTone::Warning);
        // Undone with its transaction: news, no fault.
        assert_eq!(note_tone(jnana_db::NoteTone::Muted), NoteTone::Info);
    }

    /// A statement whose outcome nobody knows takes no fate mark from its
    /// transaction (phase 23). The link dropped while it ran, so "· rolled
    /// back" or "· committed" would answer in one word the question the
    /// note beside it says cannot be answered — and if the COMMIT landed on
    /// the server after all, "rolled back" is a false statement about data
    /// that exists.
    #[test]
    fn an_unknown_outcome_takes_no_fate_from_its_transaction() {
        let marked = |tone: Option<jnana_db::NoteTone>| {
            let note = tone.map(|t| (t, "The connection dropped while this statement ran.".to_string()));
            let latest = ActivityEntry { note, ..entry(Origin::User, Ok("41 updated".into())) };
            // The rule as `render_row` applies it, without a window.
            !matches!(latest.note, Some((jnana_db::NoteTone::Unknown, _)))
        };
        assert!(!marked(Some(jnana_db::NoteTone::Unknown)), "nobody knows: the row says so and says nothing else");
        // The link dropped inside an open transaction with no COMMIT in
        // flight: the server did roll it back, db says so with `Muted`, and
        // the mark agrees with the note rather than contradicting it.
        assert!(marked(Some(jnana_db::NoteTone::Muted)), "a known rollback is marked");
        assert!(marked(Some(jnana_db::NoteTone::Warning)), "a drift note says nothing about the transaction's fate");
        assert!(marked(None), "and an ordinary row is marked");
    }

    #[test]
    fn notices_read_verbatim_under_the_run() {
        let notice = |severity: &'static str, message: &str, detail: Option<&str>| jnana_db::Notice {
            severity,
            message: message.into(),
            detail: detail.map(str::to_string),
            hint: None,
        };
        let mut e = entry(Origin::User, Ok("3 rows".into()));
        assert!(notice_lines(&e).is_empty());
        e.notices = vec![
            notice("NOTICE", "table is large", Some("7,000 rows")),
            notice("Warning", "Warning (Code 1365): Division by 0", None),
            notice("OUTPUT", "hello", None),
        ];
        assert_eq!(
            notice_lines(&e),
            vec!["NOTICE: table is large", "DETAIL: 7,000 rows", "Warning (Code 1365): Division by 0", "hello"]
        );
    }

    /// A failed statement shows the server's error in full under its row
    /// (QA 24): before this the status column truncated it to "ERROR 42703:
    /// colu…" and nothing anywhere carried LINE, the caret or HINT. After
    /// Messages went, that was the full text's only remaining home.
    ///
    /// Built from what the driver really writes, through db's own code
    /// path, and sent with the leading whitespace a file run sends. The
    /// first version of this test used a hand-written string with `LINE`
    /// and the caret inside the status text, a shape the real path never
    /// produces: the server sends a position, not those lines, and the row
    /// keeps it moved into the trimmed SQL. That test passed while the
    /// screen showed one line (QA 24d).
    #[test]
    fn a_failed_statement_shows_the_servers_error_in_full() {
        let sent = "  \n  select refund_at from orders\n";
        let raw = jnana_db::pg_error_for_test(
            "42703",
            "column \"refund_at\" does not exist",
            Some(13),
            Some("the column was dropped"),
            Some("Perhaps you meant \"orders.refunded_at\"."),
        );
        let e = ActivityEntry::failed_for_test(Engine::Postgres, sent, &raw);
        assert_eq!(e.sql, "select refund_at from orders");
        assert_eq!(e.error_position, Some(7), "the server's position, moved into the trimmed text");

        let lines = error_lines(&e);
        // psql's order, which board q23-run-failed shows: the message, the
        // excerpt pointing into it, then DETAIL and HINT. The caret keeps
        // its leading spaces, which is the whole point of it.
        assert_eq!(lines[0], "ERROR 42703: column \"refund_at\" does not exist");
        assert_eq!(lines[1], "LINE 1: select refund_at from orders;");
        assert_eq!(lines[2], "               ^");
        assert!(lines[3].starts_with("DETAIL"), "DETAIL comes after the excerpt: {lines:?}");
        assert!(lines[4].starts_with("HINT"), "and HINT after that: {lines:?}");
        assert_eq!(lines.len(), 5, "nothing else: {lines:?}");

        // No position, no excerpt: MySQL never sends one and Jnana's Oracle
        // driver keeps none. A caret guessed from the name the message
        // quotes would be Jnana inventing where the error is.
        let guessless = ActivityEntry { error_position: None, ..ActivityEntry::failed_for_test(Engine::Postgres, sent, &raw) };
        let lines = error_lines(&guessless);
        assert!(!lines.iter().any(|l| l.starts_with("LINE ") || l.trim() == "^"), "no position, no excerpt: {lines:?}");
        assert_eq!(lines.len(), 3, "the message, DETAIL and HINT alone: {lines:?}");

        // A statement that succeeded has no error to show.
        let ok = ActivityEntry { engine: Some(Engine::Postgres), ..entry(Origin::User, Ok("3 rows".into())) };
        assert!(error_lines(&ok).is_empty());

        // A driver or transport failure is not the server's words and is
        // never drawn in the server's voice: the engine's parser gives it
        // no code, so it is left out of the mono block.
        let driver = ActivityEntry { engine: Some(Engine::Postgres), ..entry(Origin::User, Err("connection refused (os error 61)".into())) };
        assert!(error_lines(&driver).is_empty(), "a driver error is not the server speaking");

        // With no engine there is no parser to vouch for it either.
        let unknown = ActivityEntry { engine: None, ..ActivityEntry::failed_for_test(Engine::Postgres, sent, &raw) };
        assert!(error_lines(&unknown).is_empty());

        // Notices come while it runs, the error ends it: that order.
        let mut e = ActivityEntry::failed_for_test(Engine::Postgres, sent, &raw);
        e.notices = vec![jnana_db::Notice { severity: "NOTICE", message: "table is large".into(), detail: None, hint: None }];
        let all: Vec<String> = notice_lines(&e).into_iter().chain(error_lines(&e)).collect();
        assert_eq!(all.first().unwrap(), "NOTICE: table is large");
        assert!(all.last().unwrap().starts_with("HINT"), "the error has the last word: {all:?}");
    }

    /// A failed step of a code run shows its error in the server's words
    /// too, by the same test the query row uses (QA 24, finding 4). Opening
    /// the run's head and finding the failed statement with nothing to say
    /// about why it failed is the same defect one level down.
    #[test]
    fn a_failed_step_shows_its_error_by_the_same_test_as_a_row() {
        let raw = jnana_db::pg_error_for_test("42703", "column \"o.totl\" does not exist", Some(8), None, Some("Perhaps you meant \"o.total\"."));
        let failed = ActivityEntry::failed_for_test(Engine::Postgres, "select o.totl from orders o", &raw);
        // The step row is given `notices` then the error, as the query row is.
        let lines: Vec<String> = notice_lines(&failed).into_iter().chain(error_lines(&failed)).collect();
        assert_eq!(lines.len(), 4, "every line of the chain, excerpt included: {lines:?}");
        assert_eq!(lines[0], "ERROR 42703: column \"o.totl\" does not exist");
        // The excerpt reaches a step row too: a step with the error alone
        // and no caret is the same defect one level down.
        assert_eq!(lines[1], "LINE 1: select o.totl from orders o;");
        assert_eq!(lines[2], "               ^");
        assert_eq!(lines[3], "HINT: Perhaps you meant \"o.total\".");

        // A driver failure is not the server speaking and never fills the
        // server's slot — the same rule as the query row, so a step and a
        // row cannot disagree about whose words they are showing.
        let driver = ActivityEntry { engine: Some(Engine::Postgres), ..entry(Origin::User, Err("connection reset by peer".into())) };
        let none: Vec<String> = notice_lines(&driver).into_iter().chain(error_lines(&driver)).collect();
        assert!(none.is_empty(), "a driver error stays out of the server's slot: {none:?}");
    }

    fn entry(origin: Origin, status: Result<String, String>) -> ActivityEntry {
        ActivityEntry {
            at: chrono::Local::now(),
            connection: "shop".into(),
            connection_id: None,
            seq: 1,
            origin,
            sql: "SELECT *\n  FROM orders".into(),
            elapsed: std::time::Duration::from_millis(12),
            status,
            session: None,
            lane: None,
            pid: None,
            binds: None,
            engine: Some(Engine::Postgres),
            agent: None,
            name: None,
            ..Default::default()
        }
    }

    #[test]
    fn copy_row_has_the_whole_statement_and_the_whole_error() {
        let error = "relation \"ordres\" does not exist\nLINE 1: SELECT * FROM ordres".to_string();
        let text = row_text(&entry(Origin::User, Err(error.clone())));
        let parts: Vec<&str> = text.split('\t').collect();
        assert_eq!(parts[1], "You");
        assert_eq!(parts[2], "shop");
        assert_eq!(parts[3], "", "no session id known");
        assert_eq!(parts[4], "SELECT *\n  FROM orders", "the SQL as it was sent");
        assert!(text.ends_with(&error), "the whole error");
        assert_eq!(row_text(&entry(Origin::Internal, Ok("3 rows".into()))).split('\t').nth(1), Some("Jnana"));
    }

    /// PostgreSQL's "POSITION: n" line is for locating, not copied.
    #[test]
    fn copy_row_drops_the_position_line() {
        let text = row_text(&entry(Origin::User, Err("relation \"ordres\" does not exist\nPOSITION: 15".into())));
        assert!(text.ends_with("relation \"ordres\" does not exist"), "{text}");
        assert!(!text.contains("POSITION"));
    }

    #[test]
    fn a_bound_statement_copies_with_literals() {
        let stmt = BoundStatement {
            sql: "UPDATE public.orders SET status = $1 WHERE id = $2".into(),
            binds: vec![Bind::new("status", "text", Some("cancelled".into())), Bind::new("id", "int8", Some("10".into()))],
        };
        let e = ActivityEntry { sql: stmt.sql.clone(), binds: Some(Arc::new(stmt)), ..entry(Origin::User, Ok("1 row".into())) };
        assert_eq!(e.literal_sql().as_deref(), Some("UPDATE public.orders SET status = 'cancelled' WHERE id = 10"));
    }

    #[test]
    fn the_pid_tags_the_connections_outside_the_pool() {
        let with = |lane, pid: Option<&str>| ActivityEntry { lane, pid: pid.map(str::to_string), ..entry(Origin::Internal, Ok("1 row".into())) };
        assert_eq!(pid_cell(&with(Some(Lane::Query), Some("25398"))), ("pid 25398".into(), None, "Query connection"));
        let (pid, tag, title) = pid_cell(&with(Some(Lane::Ui), Some("25366")));
        assert_eq!((pid.as_str(), tag), ("pid 25366", Some("UI")));
        assert_eq!(title, "The app’s own connection for schema browsing and completion");
        assert_eq!(pid_cell(&with(Some(Lane::Cancel), Some("25370"))).1, Some("Cancel"));
        assert_eq!(pid_cell(&with(None, None)).0, "");
        assert!(row_text(&with(Some(Lane::Ui), Some("25366"))).contains("pid 25366 UI"));
    }
}
