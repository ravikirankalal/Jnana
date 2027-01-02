//! Query names in the tab (phase 12): naming on run, the note after a run,
//! Rename query…, Let Jnana name it, Keep the old name, Name queries in this
//! file, and the names the tab title and the location row show. The rules
//! are `jnana_db::names`; the plan is [`crate::naming`].
//!
//! Not here: how long the note stays (`leaving`).

use std::ops::Range;
use std::sync::Arc;

use gpui_kit::base::{ElementExt as _, TestSupportExt as _};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Focusable as _, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder as _, relative, rems,
};
use jnana_db::Engine;
use jnana_db::gate::RunName;
use jnana_db::history::{History, NamedBy};
use jnana_db::names::{self, Above, Decision};
use jnana_ui::{AppIcon, AppPrefs};

use super::{QueryTab, RunKind};
use crate::naming::{self, Note, Options, Plan};

mod leaving;

/// The narrowest editor the note floats over, in rem.
pub(super) const FLOATS_FROM: f32 = 30.;

/// What [`QueryTab::name_statement_by`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentNameOutcome {
    /// The agent's name is on the line above the statement.
    Written,
    /// The user's own name was there: kept ("kept the user's name").
    KeptUserName,
    /// Another comment sits directly above: left alone ("kept the existing comment").
    KeptComment,
    /// A command (SET, SHOW, BEGIN, …) or no statement there: never named.
    NotNameable,
}

/// The note under the editor after a run that named (boards Main,
/// EditedRerun, FileScript).
pub(super) struct NameNote {
    note: Note,
    /// The editor's text right after the naming edit: Undo and Keep the old
    /// name act only while it is unchanged.
    text_after: String,
    /// It goes by itself.
    time: leaving::Time,
}

impl QueryTab {
    fn history(&self, cx: &App) -> Option<Arc<History>> {
        jnana_connections::StatementLog::global(cx).read(cx).history()
    }

    /// Whether naming may write into this tab's text: query tabs always; a .sql file only with Preferences › In .sql files too.
    /// Never a table tab's table query (it is not in the editor).
    fn names_allowed(&self, cx: &App) -> bool {
        let user_file = self.file.is_some() && !self.needs_name();
        !user_file || AppPrefs::global(cx).prefs().names.in_files
    }

    fn name_options(&self, cx: &App) -> Options {
        let prefs = AppPrefs::global(cx).prefs();
        Options { add: prefs.names.on_run, rename: prefs.names.rename_on_change }
    }

    /// Plans names for statements `which` of the editor's text.
    fn plan_names(&self, which: &[usize], engine: Engine, options: Options, cx: &App) -> Plan {
        let text = self.editor.read(cx).value().to_string();
        let ranges: Vec<Range<usize>> = self.statements.iter().map(|s| s.range().clone()).collect();
        let connection = self.connection(cx);
        let history = self.history(cx);
        let lookup = move |name: &str| -> Option<jnana_db::history::NameRecord> {
            let (history, connection) = (history.as_ref()?, connection?);
            history.name_record(connection, name).ok().flatten()
        };
        naming::plan(&text, &ranges, which, engine, options, &lookup)
    }

    /// Writes `plan`'s edits as one replacement (one undo step), keeping the
    /// cursor and selection where they were in the text, and records the
    /// names written in History. The statements are split again.
    fn apply_names(&mut self, plan: &Plan, engine: Engine, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.editor.read(cx).value().to_string();
        let Some((span, new)) = naming::span(&text, &plan.edits) else { return };
        let selection = self.editor.read(cx).selected_range();
        let after = naming::shift(selection.start, &plan.edits)..naming::shift(selection.end, &plan.edits);
        self.editor.update(cx, |editor, cx| {
            editor.set_selected_range(span, cx);
            editor.replace(new, window, cx);
            editor.set_selected_range(after, cx);
        });
        // Jnana's own writing, not the user's typing.
        self.written_text = Some(self.sql(cx));
        self.jnana_wrote(&text, cx);
        jnana_connections::acts::record(jnana_connections::acts::Subject::Tab(cx.entity_id().as_u64()), jnana_connections::acts::Did::Edited, Some(jnana_connections::acts::Who::Jnana), cx);
        // Recorded before the run: a name Jnana wrote is Jnana's even when
        // the run then fails or is cancelled.
        if let (Some(history), Some(connection)) = (self.history(cx), self.connection(cx)) {
            for named in plan.written() {
                // Naming leaves the SQL as it was: read it from the old text.
                let sql = self.statements.get(named.statement).and_then(|s| text.get(s.range().clone())).unwrap_or_default();
                history.record_name(connection, Some(engine), sql, &named.name, NamedBy::Jnana);
            }
        }
        self.on_text_edited(window, cx);
    }

    /// Before a run of `kind`: names its statements as Preferences say
    /// (one undo step) and returns the names History records with the run,
    /// numbered in the order the run sends them. A selection is named only
    /// when it is exactly one statement.
    pub(super) fn name_before_run(&mut self, kind: RunKind, engine: Engine, window: &mut Window, cx: &mut Context<Self>) -> Vec<RunName> {
        self.name_note = None;
        if kind == RunKind::Table || self.statements.is_empty() {
            return Vec::new();
        }
        let selection = self.editor.read(cx).selected_range();
        let which: Vec<usize> = match kind {
            RunKind::Script => (0..self.statements.len()).collect(),
            RunKind::Numbered(ix) => vec![ix],
            RunKind::Range(first, last) => (first..=last).collect(),
            RunKind::Statement if selection.is_empty() => self.cursor_statement.into_iter().collect(),
            RunKind::Statement => {
                let text = self.editor.read(cx).value().to_string();
                let picked = text.get(selection.clone()).unwrap_or_default();
                let trimmed_start = selection.start + (picked.len() - picked.trim_start().len());
                self.statements
                    .iter()
                    .position(|s| s.range().start == trimmed_start && text[s.range().clone()].trim() == picked.trim().trim_end_matches(';').trim())
                    .into_iter()
                    .collect()
            }
            RunKind::Table => Vec::new(),
        };
        let options = if self.names_allowed(cx) && !self.deleted_under_it(cx) { self.name_options(cx) } else { Options { add: false, rename: false } };
        let plan = self.plan_names(&which, engine, options, cx);
        let ran = which.len().max(1);
        if !plan.edits.is_empty() {
            self.apply_names(&plan, engine, window, cx);
            let starts: Vec<usize> = self.statements.iter().map(|s| s.range().start).collect();
            if let Some(note) = Note::of(&plan, if kind == RunKind::Script { self.statements.len() } else { ran }, &|ix| starts.get(ix).copied().unwrap_or(0)) {
                self.name_note = Some(NameNote { note, text_after: self.editor.read(cx).value().to_string(), time: leaving::Time::new(window, cx) });
            }
        }
        // The run's own numbering: a script sends every statement, the
        // others one.
        let first = which.first().copied().unwrap_or(0);
        plan.names
            .iter()
            .map(|n| RunName {
                statement: if kind == RunKind::Script { n.statement } else { n.statement - first },
                name: n.name.clone(),
                by: n.by.clone(),
                was: n.was.clone(),
                reason: None,
            })
            .collect()
    }

    /// Name queries in this file (palette): names every statement without a
    /// name, without running anything. One undo step. A query whose Jnana
    /// name no longer fits is renamed too when Preferences say so.
    pub fn name_queries_in_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(engine) = self.engine(cx) else { return };
        if self.statements.is_empty() {
            return;
        }
        let rename = AppPrefs::global(cx).prefs().names.rename_on_change;
        let which: Vec<usize> = (0..self.statements.len()).collect();
        let plan = self.plan_names(&which, engine, Options { add: true, rename }, cx);
        if plan.edits.is_empty() {
            self.name_note = None;
            cx.notify();
            return;
        }
        let named = plan.written().count();
        self.apply_names(&plan, engine, window, cx);
        self.name_note = Some(NameNote {
            note: Note::Script { ran: 0, named },
            text_after: self.editor.read(cx).value().to_string(),
            time: leaving::Time::new(window, cx),
        });
        cx.notify();
    }

    /// The statement starting at byte `stmt_start`, if any.
    fn statement_starting(&self, stmt_start: usize) -> Option<usize> {
        self.statements.starting_at(stmt_start)
    }

    /// Writes `name` above the statement at `ix` (adding the line or
    /// replacing the Jnana line already there), one undo step, and records
    /// who wrote it. Another comment directly above is never touched: the
    /// name then goes nowhere.
    fn write_name(&mut self, ix: usize, name: &str, by: NamedBy, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // The user's own naming is their typing; Jnana's and an agent's waits.
        if by != NamedBy::User && self.deleted_under_it(cx) {
            return false;
        }
        let Some(engine) = self.engine(cx) else { return false };
        let Some(range) = self.statements.get(ix).map(|s| s.range().clone()) else { return false };
        let text = self.editor.read(cx).value().to_string();
        let name = name.trim();
        if name.is_empty() {
            return false;
        }
        let decision = match names::above(&text, range.start, engine).0 {
            Above::Nothing => Decision::Add(name.to_string()),
            Above::Jnana(old) if old == name => Decision::Keep,
            Above::Jnana(old) => Decision::Update { old, new: name.to_string() },
            Above::OtherComment => return false,
        };
        let sql = text.get(range.clone()).unwrap_or_default().to_string();
        if let Some(edit) = names::edit(&text, range.start, &decision, engine) {
            let selection = self.editor.read(cx).selected_range();
            let edits = vec![edit.clone()];
            let after = naming::shift(selection.start, &edits)..naming::shift(selection.end, &edits);
            self.editor.update(cx, |editor, cx| {
                editor.set_selected_range(edit.0, cx);
                editor.replace(edit.1, window, cx);
                editor.set_selected_range(after, cx);
            });
            // The change the replace sends is not the user's typing.
            if by != NamedBy::User {
                self.written_text = Some(self.sql(cx));
                self.jnana_wrote(&text, cx);
            }
            if by == NamedBy::Jnana {
                jnana_connections::acts::record(jnana_connections::acts::Subject::Tab(cx.entity_id().as_u64()), jnana_connections::acts::Did::Edited, Some(jnana_connections::acts::Who::Jnana), cx);
            }
            self.on_text_edited(window, cx);
        }
        if let (Some(history), Some(connection)) = (self.history(cx), self.connection(cx)) {
            history.record_name(connection, Some(engine), &sql, name, by.clone());
        }
        if let Some(connection) = self.connection(cx) {
            jnana_ui::QueryRenamed::notify(connection, sql, name, by, cx);
        }
        true
    }

    /// Rename query… (palette, ⌘E's ⋯, ⌘K on a query): a dialog on the
    /// comment of the statement starting at byte `stmt_start`, with Let
    /// Jnana name it in its menu. A name typed here is the user's: later
    /// runs keep it.
    pub fn rename_query_at(&mut self, stmt_start: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.statement_starting(stmt_start).or(self.cursor_statement) else { return };
        let Some(engine) = self.engine(cx) else { return };
        let text = self.editor.read(cx).value().to_string();
        let Some(statement) = self.statements.get(ix).cloned() else { return };
        let sql = text.get(statement.range().clone()).unwrap_or_default().to_string();
        let other_comment = matches!(names::above(&text, statement.range().start, engine).0, Above::OtherComment);
        let current = statement.name().map(str::to_string).or_else(|| names::generate(&sql, engine)).unwrap_or_default();
        let input = cx.new(|cx| InputState::new(window, cx).default_value(current));
        // Typing replaces the name, as in the app's other renames.
        input.update(cx, |input, cx| input.select_all(window, cx));
        let tab = cx.entity().downgrade();
        let first = std::cell::Cell::new(true);
        let width = rems(28.).to_pixels(window.rem_size());
        let hint: SharedString = if other_comment {
            "This query has your own comment directly above it, so Jnana leaves it unnamed.".into()
        } else {
            "Written as -- jnana: on the line above the query. A name you type is yours: runs keep it.".into()
        };
        let apply = {
            let (tab, input) = (tab.clone(), input.clone());
            move |window: &mut Window, cx: &mut App| {
                let name = input.read(cx).value().to_string();
                _ = tab.update(cx, |this, cx| this.write_name(ix, &name, NamedBy::User, window, cx));
            }
        };
        let let_jnana = {
            let tab = tab.clone();
            move |window: &mut Window, cx: &mut App| {
                _ = tab.update(cx, |this, cx| this.let_jnana_name(ix, window, cx));
            }
        };
        window.open_dialog(cx, move |dialog, window, cx| {
            if first.replace(false) {
                input.read(cx).focus_handle(cx).focus(window, cx);
            }
            let theme = cx.theme();
            let (on_ok, on_button) = (apply.clone(), apply.clone());
            let let_jnana = let_jnana.clone();
            dialog
                .w(width)
                .title("Rename query")
                .on_ok(move |_, window, cx| {
                    on_ok(window, cx);
                    true
                })
                .child(
                    v_flex()
                        .gap_2()
                        .child(Input::new(&input).disabled(other_comment))
                        .child(div().text_xs().text_color(theme.muted_foreground).child(hint.clone())),
                )
                .footer(jnana_ui::system::Answers::new(
                    DialogFooter::new()
                        .child(
                            jnana_ui::IconButton::new("rename-query-menu", AppIcon::More, "More actions")
                                .when(other_comment, |b| b.disabled_because("the comment above is not Jnana’s to replace"))
                                .dropdown_menu(move |menu: PopupMenu, _, _| {
                                    let let_jnana = let_jnana.clone();
                                    menu.item(PopupMenuItem::new("Let Jnana name it").on_click(move |_, window, cx| {
                                        let_jnana(window, cx);
                                        window.close_dialog(cx);
                                    }))
                                }),
                        )
                        .child(div().flex_1())
                        .child(Button::new("rename-query-cancel").label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
                        .child(Button::new("rename-query-ok").primary().label("Rename").disabled(other_comment).on_click(move |_, window, cx| {
                            on_button(window, cx);
                            window.close_dialog(cx);
                        })),
                ))
        });
    }

    /// Names the statement starting at byte `stmt_start` during an agent's
    /// work (MCP open_file, edit_file, run_file): nothing above, or a name
    /// Jnana or an agent wrote, takes `name`; the user's own name and any
    /// other comment stay. The edit is one undo step of its own, right
    /// after the agent's edit.
    ///
    /// `by` says who the name is actually from: `NamedBy::Agent(…)` for one
    /// the agent wrote, `NamedBy::Jnana` for one Jnana generated on its
    /// behalf (phase 23, defect 4). What is stored has to be what the agent
    /// is told, or `history.db` and the answer disagree about who named a
    /// statement — which is how one whole-file run came to record three
    /// different authors.
    pub fn name_statement_by(&mut self, stmt_start: usize, name: &str, by: NamedBy, window: &mut Window, cx: &mut Context<Self>) -> AgentNameOutcome {
        let Some(engine) = self.engine(cx) else { return AgentNameOutcome::NotNameable };
        let Some(ix) = self.statement_starting(stmt_start) else { return AgentNameOutcome::NotNameable };
        let text = self.editor.read(cx).value().to_string();
        let Some(sql) = self.statements.get(ix).and_then(|s| text.get(s.range().clone())).map(str::to_string) else {
            return AgentNameOutcome::NotNameable;
        };
        // A command has no name of its own: the terminal's rule, so a file
        // and a terminal agree (`SELEC 1` is a statement, if a broken one).
        if jnana_terminal::names::is_command(&sql) || name.trim().is_empty() {
            return AgentNameOutcome::NotNameable;
        }
        match names::above(&text, stmt_start, engine).0 {
            Above::OtherComment => return AgentNameOutcome::KeptComment,
            // The agent's edit already wrote this name: record it as the agent's.
            Above::Jnana(current) if current.trim() == name.trim() => {
                if let (Some(history), Some(connection)) = (self.history(cx), self.connection(cx)) {
                    history.record_name(connection, Some(engine), &sql, name.trim(), by.clone());
                }
                if let Some(connection) = self.connection(cx) {
                    jnana_ui::QueryRenamed::notify(connection, sql, name.trim(), by.clone(), cx);
                }
                return AgentNameOutcome::Written;
            }
            Above::Jnana(current) => {
                let record = match (self.history(cx), self.connection(cx)) {
                    (Some(history), Some(connection)) => history.name_record(connection, &current).ok().flatten(),
                    _ => None,
                };
                if !record.is_some_and(|r| matches!(r.by, NamedBy::Jnana | NamedBy::Agent(_))) {
                    return AgentNameOutcome::KeptUserName;
                }
            }
            Above::Nothing => {}
        }
        if self.write_name(ix, name, by, window, cx) {
            AgentNameOutcome::Written
        } else {
            AgentNameOutcome::NotNameable
        }
    }

    /// Let Jnana name it: a name made from the SQL, Jnana's again, so it
    /// follows the query when it changes.
    fn let_jnana_name(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(engine) = self.engine(cx) else { return };
        let text = self.editor.read(cx).value().to_string();
        let Some(sql) = self.statements.get(ix).and_then(|s| text.get(s.range().clone())).map(str::to_string) else { return };
        if let Some(name) = names::generate(&sql, engine) {
            self.write_name(ix, &name, NamedBy::Jnana, window, cx);
            self.name_note = None;
            cx.notify();
        }
    }

    /// Keep the old name (note after a rename): puts the old name back and
    /// marks it as the user's, so later runs leave it.
    fn keep_old_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(NameNote { note: Note::Renamed { statement_start, was, .. }, .. }) = self.name_note.take() else { return };
        if let Some(ix) = self.statement_starting(statement_start) {
            self.write_name(ix, &was, NamedBy::User, window, cx);
        }
        cx.notify();
    }

    /// Undo (⌘Z) from the note: takes the naming out while the text is as
    /// the naming left it.
    fn undo_naming(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(note) = self.name_note.take() else { return };
        if self.editor.read(cx).value().as_ref() == note.text_after {
            // The editor's own Undo: the naming was its last edit.
            self.editor.focus_handle(cx).focus(window, cx);
            window.dispatch_action(Box::new(gpui_kit::component::input::Undo), cx);
        }
        cx.notify();
    }

    /// The name of the statement the location row and a one-statement
    /// tab's title show: the only statement's, else the cursor's.
    pub fn query_name(&self) -> Option<SharedString> {
        let ix = if self.statements.len() == 1 { Some(0) } else { self.cursor_statement };
        ix.and_then(|ix| self.statements.get(ix)).and_then(|s| s.name()).map(|n| SharedString::from(n.to_string()))
    }

    /// The last part of the location row for this tab: the query's name in
    /// a query tab (board Main); `None` for a file (the row shows its file
    /// name) or a table tab.
    pub fn location_name(&self) -> Option<SharedString> {
        if self.table.is_some() || (self.file.is_some() && !self.needs_name()) {
            return None;
        }
        self.query_name()
    }

    /// The tab's title from its query's name: a query tab (no file of the
    /// user's) with exactly one statement, named (board Main).
    pub(super) fn title_from_name(&self) -> Option<SharedString> {
        let user_file = self.file.is_some() && !self.needs_name();
        if user_file || self.statements.len() != 1 {
            return None;
        }
        self.statements.get(0).and_then(|s| s.name()).map(|n| SharedString::from(n.to_string()))
    }

    /// The note after a run that named: floating in the editor's top right
    /// corner (left of its tools, which place it), or, with `under`, a row
    /// under the code that wraps.
    pub(super) fn render_name_note(&self, under: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let current = self.name_note.as_ref()?;
        // The pill is about the text the naming left: any edit since hides it.
        if self.editor.read(cx).value().as_ref() != current.text_after {
            return None;
        }
        let note = &current.note;
        let theme = cx.theme().clone();
        let headline = SharedString::from(note.headline());
        let was = note.was().map(SharedString::from);
        let renamed = matches!(note, Note::Renamed { .. });
        let start = match note {
            Note::Named { statement_start, .. } => Some(*statement_start),
            Note::Renamed { .. } | Note::Script { .. } => None,
        };
        let undo_label = if cfg!(target_os = "macos") { "Undo ⌘Z" } else { "Undo Ctrl+Z" };
        let action = |id: &'static str, label: &'static str| Button::new(id).link().xsmall().label(label);
        let (unseen, held) = current.time.wants_telling();
        let drawn = cx.entity().downgrade();
        // Boards Main and EditedRerun: a small floating pill at the top
        // right of the editor, over the text, not a bar under it.
        Some(
            h_flex()
                .id("query-name-note")
                .test_support()
                .role(gpui_kit::Role::Status)
                .aria_label(headline.clone())
                .track_focus(&current.time.focus)
                // A click on its words leaves the keyboard where it is.
                .on_mouse_down(gpui_kit::MouseButton::Left, |_, window, _| window.prevent_default())
                .on_hover(cx.listener(|this, over: &bool, window, cx| this.hold_name_note(Some(*over), None, window, cx)))
                // Drawn, its time starts. And the pointer can leave while the
                // note isn't drawn (another tab in front), which no hover tells.
                .on_prepaint(move |bounds, window, cx| {
                    let left = held && !bounds.contains(&window.mouse_position());
                    if unseen || left {
                        window.defer(cx, move |window, cx| {
                            _ = drawn.update(cx, |this, cx| {
                                if left {
                                    this.hold_name_note(Some(false), None, window, cx);
                                }
                                this.name_note_seen(window, cx);
                            })
                        });
                    }
                })
                .map(|this| {
                    if under {
                        this.w_full().flex_none().flex_wrap().border_t_1()
                    } else {
                        this.max_w(relative(1.)).border_1().rounded(theme.radius).shadow_md().occlude()
                    }
                })
                .pl_2p5()
                .pr_1()
                .py_0p5()
                .gap_1p5()
                .items_center()
                .text_size(rems(0.75))
                .bg(theme.popover)
                .text_color(theme.popover_foreground)
                .border_color(theme.border)
                // The board's mark for a name Jnana made. One piece with the
                // words, so a wrapping row never leaves it alone on a line.
                .child(
                    h_flex()
                        .id("name-note-said")
                        .test_support()
                        .min_w_0()
                        .items_start()
                        .gap_1p5()
                        .child(div().id("name-note-star").test_support().flex_none().text_color(theme.link).child("✦"))
                        .child(div().id("name-note-headline").test_support().min_w_0().child(headline)),
                )
                .when_some(was, |this, was| {
                    let whole = was.clone();
                    this.child(
                        div()
                            .id("name-note-was")
                            .min_w_0()
                            .truncate()
                            .text_color(theme.muted_foreground)
                            .tooltip(move |window, cx| Tooltip::new(whole.clone()).build(window, cx))
                            .child(was),
                    )
                })
                .when_some(start, |this, start| {
                    this.child(action("name-note-rename", "Rename").on_click(cx.listener(move |this, _, window, cx| this.rename_query_at(start, window, cx))))
                })
                .when(renamed, |this| {
                    this.child(action("name-note-keep", "Keep the old name").on_click(cx.listener(|this, _, window, cx| this.keep_old_name(window, cx))))
                })
                .child(action("name-note-undo", undo_label).on_click(cx.listener(|this, _, window, cx| this.undo_naming(window, cx))))
                .into_any_element(),
        )
    }
}
