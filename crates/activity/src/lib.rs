//! The Activity view: every statement Jnana sent to a server, by you or by
//! Jnana itself, newest first (decision D5).
//!
//! It reads the [`StatementLog`] by cursor: on [`LogEvent::Appended`] it
//! reads only what it has not seen, and only when it has been painted since
//! its last read; a view nobody shows reads when it is next drawn. The "show
//! internal" preference filters what it holds, without a new read.

use std::collections::VecDeque;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::table::{Column, DataTable, TableDelegate, TableEvent, TableState};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use gpui_kit::{
    FontWeight,
    App, AppContext as _, ClipboardItem, Context, Entity, FocusHandle, Focusable, InteractiveElement as _,
    DismissEvent, ElementId, IntoElement, ParentElement as _, Pixels, Point, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window, div, prelude::FluentBuilder as _, rems,
};
use jnana_connections::{LogEvent, StatementLog};
use jnana_db::{ActivityEntry, Lane, Origin};
use jnana_ui::actions::{CopyCell, CopyRow, RESULTS_CONTEXT};
use jnana_ui::{AppIcon, AppPrefs};

/// Characters of a statement shown in its single-line cell.
const STATEMENT_CHARS: usize = 400;

/// Entries a view keeps (the ring's capacity).
const KEPT: usize = 5_000;

pub struct ActivityView {
    table: Entity<TableState<ActivityGrid>>,
    /// Everything read so far, newest first (at most [`KEPT`]).
    all: VecDeque<ActivityEntry>,
    /// The last sequence number read.
    cursor: u64,
    /// Drawn since the last read: an append reads at once.
    painted: bool,
    /// An append arrived while not drawn: read when next drawn.
    behind: bool,
    /// Reads done (the headless tests' probe).
    reads: usize,
    /// The row menu shown, where the right-click landed (C3).
    menu: Option<(Entity<PopupMenu>, Point<Pixels>, Subscription)>,
    /// Where the last mouse-down in the table landed (captured before the
    /// table handles it), to place the row menu.
    right_click_at: std::rc::Rc<std::cell::Cell<Point<Pixels>>>,
    _subscriptions: Vec<Subscription>,
}

impl ActivityView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let grid = ActivityGrid { entries: Vec::new() };
        let table = cx.new(|cx| {
            TableState::new(grid, window, cx)
                .cell_selectable(true)
                .row_selectable(true)
                .row_header(false)
                .col_movable(false)
                .sortable(false)
        });
        let log = StatementLog::global(cx);
        let subscriptions = vec![
            cx.subscribe(&log, |this, _, event, cx| match event {
                LogEvent::Appended { .. } => {
                    if this.painted {
                        this.read_new(cx);
                    } else {
                        this.behind = true;
                    }
                }
                LogEvent::Cleared => this.clear(cx),
            }),
            // Re-filtered locally: no new read.
            cx.observe_global::<AppPrefs>(|this, cx| this.refilter(cx)),
            // The table selects cells, so a right-click marks a cell and the
            // table's own row menu never opens: the view opens it (C3).
            cx.subscribe_in(&table, window, |this, _, event: &TableEvent, window, cx| {
                if let TableEvent::RightClickedCell(row, _) = event {
                    this.open_row_menu(*row, window, cx);
                }
            }),
        ];
        let mut view = Self {
            table,
            all: VecDeque::new(),
            cursor: 0,
            painted: false,
            behind: false,
            reads: 0,
            menu: None,
            right_click_at: Default::default(),
            _subscriptions: subscriptions,
        };
        view.read_new(cx);
        view
    }

    /// Entries the log holds that this view shows (the Activity tab's
    /// badge): from the log's counts, so a pane not drawn yet counts too.
    pub fn logged_count(cx: &App) -> usize {
        let (user, all) = StatementLog::global(cx).read(cx).counts();
        if AppPrefs::global(cx).is_show_internal() { all } else { user }
    }

    /// Number of entries shown.
    pub fn count(&self, cx: &App) -> usize {
        self.table.read(cx).delegate().entries.len()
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
                self.all.push_front(e);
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
        let entries: Vec<ActivityEntry> = self.all.iter().filter(|e| show_internal || e.origin == Origin::User).cloned().collect();
        self.table.update(cx, |table, cx| {
            table.delegate_mut().entries = entries;
            cx.notify();
        });
        cx.notify();
    }

    /// The row menu of `row`: "Copy as literal SQL" on a row with bound
    /// values; no menu on other rows (C3).
    fn open_row_menu(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        let literal = self.table.read(cx).delegate().entries.get(row).and_then(ActivityEntry::literal_sql);
        let Some(literal) = literal else {
            self.menu = None;
            return;
        };
        let menu = PopupMenu::build(window, cx, move |menu, _, _| row_menu(menu, Some(literal.clone())));
        menu.focus_handle(cx).focus(window, cx);
        let subscription = cx.subscribe_in(&menu, window, |this, _, _: &DismissEvent, _, cx| {
            this.menu = None;
            cx.notify();
        });
        self.menu = Some((menu, self.right_click_at.get(), subscription));
        cx.notify();
    }

    /// Whether the row menu is open (test support).
    pub fn row_menu_open(&self) -> bool {
        self.menu.is_some()
    }

    fn selected_row(&self, cx: &App) -> Option<usize> {
        let table = self.table.read(cx);
        table.selected_cell().map(|(r, _)| r).or(table.selected_row())
    }

    fn copy_cell(&mut self, _: &CopyCell, _: &mut Window, cx: &mut Context<Self>) {
        let table = self.table.read(cx);
        let text = match table.selected_cell() {
            Some((r, c)) => table.delegate().copy_text(r, c),
            None => match table.selected_row() {
                Some(r) => table.delegate().copy_text(r, STATEMENT_COL),
                None => return,
            },
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    fn copy_row(&mut self, _: &CopyRow, _: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = self.selected_row(cx) else { return };
        let grid = self.table.read(cx).delegate();
        let text = (0..COLUMNS.len()).map(|c| grid.copy_text(r, c)).collect::<Vec<_>>().join("\t");
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }
}

impl Focusable for ActivityView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.table.focus_handle(cx)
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
        let empty = self.count(cx) == 0;
        div()
            .id("activity")
            .test_support()
            .key_context(RESULTS_CONTEXT)
            .on_action(cx.listener(Self::copy_cell))
            .on_action(cx.listener(Self::copy_row))
            .size_full()
            .map(|this| {
                if empty {
                    this.child(
                        h_flex()
                            .size_full()
                            .justify_center()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child("Statements you and Jnana send to a server appear here."),
                    )
                } else {
                    let at = self.right_click_at.clone();
                    this.capture_any_mouse_down(move |e, _, _| at.set(e.position)).child(
                        DataTable::new(&self.table)
                            .small()
                            .stripe(true)
                            .bordered(false)
                            .accessibility_label("Activity"),
                    )
                }
            })
            .children(self.menu.as_ref().map(|(menu, at, _)| {
                gpui_kit::deferred(gpui_kit::anchored().position(*at).child(menu.clone())).with_priority(1)
            }))
    }
}

const STATEMENT_COL: usize = 4;
const DURATION_COL: usize = 5;
/// Title, key and width in rem of each column.
const COLUMNS: [(&str, &str, f32); 7] = [
    ("Time", "time", 6.),
    ("Origin", "origin", 4.5),
    ("Connection", "connection", 8.),
    ("pid", "pid", 8.5),
    ("Statement", "statement", 28.),
    ("Duration", "duration", 6.),
    ("Result", "result", 14.),
];

struct ActivityGrid {
    entries: Vec<ActivityEntry>,
}

/// The pid cell: "pid 25398", with a tag for the connections outside the
/// pool ("UI", "Cancel") and the cell's tooltip.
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

/// A statement on one line: line breaks and runs of spaces become one space,
/// except inside quotes (a quoted name or string is kept byte for byte).
fn one_line(sql: &str, max_chars: usize) -> String {
    let mut out = String::with_capacity(sql.len().min(max_chars + 1));
    let mut count = 0;
    let mut last_space = false;
    let mut quote: Option<char> = None;
    for c in sql.chars() {
        if count >= max_chars {
            out.push('…');
            break;
        }
        match quote {
            Some(q) => {
                out.push(c);
                count += 1;
                if c == q {
                    quote = None;
                }
                last_space = false;
                continue;
            }
            None if matches!(c, '\'' | '"' | '`') => quote = Some(c),
            None => {}
        }
        if c.is_whitespace() {
            if !last_space && !out.is_empty() {
                out.push(' ');
                count += 1;
            }
            last_space = true;
        } else {
            out.push(c);
            count += 1;
            last_space = false;
        }
    }
    if quote.is_none() || out.ends_with('…') {
        out.truncate(out.trim_end().len());
    }
    out
}

/// The statement cell's text: the statement on one line, or for a bound
/// statement its first line then `  -- $1 = …` (copy C3), with the byte range
/// of the values part (drawn muted).
fn statement_cell(e: &ActivityEntry) -> (String, Option<std::ops::Range<usize>>) {
    if let (Some(b), Some(engine)) = (e.binds.as_ref().filter(|b| !b.binds.is_empty()), e.engine) {
        // The values from the bound statement itself, never found by
        // searching the SQL (a quoted name may hold "  -- ").
        let first = one_line(e.sql.lines().next().unwrap_or(""), STATEMENT_CHARS);
        let values = format!("  -- {}", b.values_line(engine, jnana_db::LiteralStyle::default()));
        let text = format!("{first}{values}");
        let start = first.len();
        let end = text.len();
        return (text, (end > start).then_some(start..end));
    }
    (one_line(&e.sql, STATEMENT_CHARS), None)
}

impl ActivityGrid {
    fn result_text(entry: &ActivityEntry) -> String {
        match &entry.status {
            Ok(s) => s.clone(),
            Err(e) => e.lines().next().unwrap_or("").to_string(),
        }
    }

    /// The full text of a cell for copying (the whole statement, the whole error).
    fn copy_text(&self, row: usize, col: usize) -> String {
        let Some(e) = self.entries.get(row) else { return String::new() };
        match col {
            0 => e.at.format("%H:%M:%S%.3f").to_string(),
            1 => origin_label(e.origin).to_string(),
            2 => e.connection.clone(),
            3 => match pid_cell(e) {
                (pid, Some(tag), _) => format!("{pid} {tag}"),
                (pid, None, _) => pid,
            },
            4 => e.copied_sql(),
            5 => jnana_db::fmt::duration(e.elapsed),
            _ => match &e.status {
                Ok(s) | Err(s) => s.clone(),
            },
        }
    }
}

impl TableDelegate for ActivityGrid {
    fn columns_count(&self, _: &App) -> usize {
        COLUMNS.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.entries.len()
    }

    fn column(&self, col_ix: usize, cx: &App) -> Column {
        let (name, key, width) = COLUMNS[col_ix];
        let rem: Pixels = cx.theme().font_size;
        Column::new(key, name)
            .width(rem * width)
            .movable(false)
            .when(col_ix == DURATION_COL, |c| c.text_right())
    }

    fn render_th(&mut self, col_ix: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        div()
            .w_full()
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .when(col_ix == DURATION_COL, |this| this.text_right())
            .child(COLUMNS[col_ix].0)
    }

    fn render_td(&mut self, row_ix: usize, col_ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        let theme = cx.theme();
        let Some(e) = self.entries.get(row_ix) else { return div().into_any_element() };
        let mono = theme.mono_font_family.clone();
        match col_ix {
            // Smaller than the row's text: centred on the row, not at its top.
            0 => h_flex()
                .h_full()
                .items_center()
                .text_xs()
                .font_family(mono)
                .text_color(theme.muted_foreground)
                .child(SharedString::from(e.at.format("%H:%M:%S").to_string()))
                .into_any_element(),
            // An agent's statement: the agent's name, in the primary tone.
            1 if e.agent.is_some() => div()
                .px_1()
                .text_xs()
                .truncate()
                .rounded(theme.radius / 2.)
                .border_1()
                .border_color(theme.primary.opacity(0.4))
                .text_color(theme.primary)
                .child(SharedString::from(e.agent.as_ref().map(|a| a.name.to_string()).unwrap_or_default()))
                .into_any_element(),
            1 => {
                let user = e.origin == Origin::User;
                div()
                    .px_1()
                    .text_xs()
                    .rounded(theme.radius / 2.)
                    .border_1()
                    .border_color(theme.border)
                    .when(user, |this| this.bg(theme.muted).text_color(theme.foreground))
                    .when(!user, |this| this.text_color(theme.muted_foreground))
                    .child(origin_label(e.origin))
                    .into_any_element()
            }
            2 => div()
                .truncate()
                .text_color(theme.muted_foreground)
                .child(SharedString::from(e.connection.clone()))
                .into_any_element(),
            3 => {
                let (pid, tag, title) = pid_cell(e);
                h_flex()
                    .id(ElementId::Name(format!("activity-pid-{}", e.seq).into()))
                    .w_full()
                    .h_full()
                    .min_w_0()
                    .gap_1p5()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(div().font_family(mono).whitespace_nowrap().child(SharedString::from(pid)))
                    .children(tag.map(|tag| {
                        div()
                            .px_1()
                            .rounded(theme.radius / 2.)
                            .border_1()
                            .border_color(theme.border)
                            .text_size(rems(0.6667))
                            .font_weight(FontWeight::MEDIUM)
                            .child(tag)
                    }))
                    .when(e.pid.is_some() || tag.is_some(), |cell| {
                        cell.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(title).build(window, cx))
                    })
                    .into_any_element()
            }
            // An agent's statement: the SQL, then the reason it gave (muted;
            // the SQL gives way first, and the tooltip has both whole).
            4 if e.agent.as_ref().is_some_and(|a| a.reason.is_some()) => {
                let (text, _) = statement_cell(e);
                let reason = e.agent.as_ref().and_then(|a| a.reason.clone()).unwrap_or_default();
                let tip: SharedString = format!("{text}\n\n{}: {reason}", e.agent.as_ref().map(|a| a.name.to_string()).unwrap_or_default()).into();
                h_flex()
                    .id(ElementId::Name(format!("activity-reason-{}", e.seq).into()))
                    .w_full()
                    .min_w_0()
                    .gap_3()
                    .child(div().flex_shrink(1.).min_w_0().truncate().font_family(mono).child(SharedString::from(text)))
                    .child(div().flex_shrink(2.).min_w_0().truncate().text_color(theme.muted_foreground).child(SharedString::from(reason.to_string())))
                    .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                    .into_any_element()
            }
            4 => {
                // A bound statement: its first line, then its values, muted (C3).
                let (text, values) = statement_cell(e);
                match values {
                    // The SQL gives way first: the values stay in view
                    // (ActivityBinds mockup).
                    Some(r) => h_flex()
                        .w_full()
                        .min_w_0()
                        .font_family(mono)
                        .child(div().flex_shrink(1.).min_w_0().truncate().child(SharedString::from(text[..r.start].to_string())))
                        .child(
                            div()
                                .flex_none()
                                .whitespace_nowrap()
                                .text_color(theme.muted_foreground)
                                .child(SharedString::from(text[r].to_string())),
                        )
                        .into_any_element(),
                    None => div().w_full().truncate().font_family(mono).child(SharedString::from(text)).into_any_element(),
                }
            }
            5 => div()
                .w_full()
                .text_right()
                .font_family(mono)
                .child(SharedString::from(jnana_db::fmt::duration(e.elapsed)))
                .into_any_element(),
            // A failure is marked by the error icon as well as its colour.
            _ if e.status.is_err() => h_flex()
                .w_full()
                .gap_1()
                .text_color(theme.danger)
                .child(Icon::new(AppIcon::Error).xsmall().flex_none())
                .child(div().min_w_0().truncate().child(SharedString::from(Self::result_text(e))))
                .into_any_element(),
            _ => div()
                .w_full()
                .truncate()
                .text_color(theme.muted_foreground)
                .child(SharedString::from(Self::result_text(e)))
                .into_any_element(),
        }
    }

    fn cell_label(&self, row_ix: usize, col_ix: usize, _: &App) -> Option<SharedString> {
        let e = self.entries.get(row_ix)?;
        Some(match col_ix {
            STATEMENT_COL => statement_cell(e).0.into(),
            6 if e.status.is_err() => format!("Failed: {}", Self::result_text(e)).into(),
            6 => Self::result_text(e).into(),
            c => self.copy_text(row_ix, c).into(),
        })
    }

    fn cell_text(&self, row_ix: usize, col_ix: usize, _: &App) -> String {
        self.copy_text(row_ix, col_ix)
    }

    /// A row with bound values offers its statement with literals (C3).
    fn context_menu(
        &mut self,
        row_ix: usize,
        menu: gpui_kit::component::menu::PopupMenu,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> gpui_kit::component::menu::PopupMenu {
        row_menu(menu, self.entries.get(row_ix).and_then(ActivityEntry::literal_sql))
    }
}

/// A row's menu: "Copy as literal SQL" when the row has bound values (C3:
/// only on rows with values; others get no menu).
fn row_menu(menu: PopupMenu, literal: Option<String>) -> PopupMenu {
    let Some(literal) = literal else { return menu };
    menu.item(PopupMenuItem::new("Copy as literal SQL").on_click(move |_, _, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(literal.clone()));
    }))
}

#[cfg(test)]
mod ui_tests;

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{ActivityGrid, one_line, pid_cell, statement_cell};
    use jnana_db::{ActivityEntry, Bind, BoundStatement, Engine, Lane, Origin};

    #[test]
    fn a_bound_statement_shows_its_values() {
        let stmt = BoundStatement {
            sql: "UPDATE public.orders SET status = $1 WHERE id = $2".into(),
            binds: vec![Bind::new("status", "text", Some("cancelled".into())), Bind::new("id", "int8", Some("10".into()))],
        };
        let e = ActivityEntry {
            at: chrono::Local::now(),
            connection: "orders".into(),
            connection_id: None,
            seq: 1,
            origin: Origin::User,
            sql: stmt.sql.clone(),
            elapsed: std::time::Duration::ZERO,
            status: Ok("1 row".into()),
            session: None,
            lane: None,
            pid: None,
            binds: Some(Arc::new(stmt)),
            engine: Some(Engine::Postgres),
            agent: None,
        };
        let (text, values) = statement_cell(&e);
        assert_eq!(text, "UPDATE public.orders SET status = $1 WHERE id = $2  -- $1 = 'cancelled', $2 = 10");
        assert_eq!(&text[values.unwrap()], "  -- $1 = 'cancelled', $2 = 10");
        // A quoted name holding "  -- " is not taken for the values.
        let mut odd = e.clone();
        let sql = "UPDATE public.\"order  -- archive\" SET status = $1 WHERE id = $2".to_string();
        odd.sql = sql.clone();
        odd.binds = Some(Arc::new(BoundStatement { sql: sql.clone(), binds: e.binds.as_ref().unwrap().binds.clone() }));
        let (text, values) = statement_cell(&odd);
        assert_eq!(text, format!("{sql}  -- $1 = 'cancelled', $2 = 10"));
        assert_eq!(values.unwrap().start, sql.len());
        assert_eq!(e.literal_sql().as_deref(), Some("UPDATE public.orders SET status = 'cancelled' WHERE id = 10"));
    }

    #[test]
    fn statements_fold_to_one_line() {
        assert_eq!(one_line("SELECT *\n  FROM t\n", 100), "SELECT * FROM t");
        assert_eq!(one_line("  SELECT 1", 100), "SELECT 1");
        assert_eq!(one_line("abcdef", 3), "abc…");
        assert_eq!(one_line("SELECT  'a  b',\n \"x  y\"", 100), "SELECT 'a  b', \"x  y\"");
    }

    #[test]
    fn quoted_text_survives_folding_and_cuts_count_characters() {
        // A doubled quote stays inside the string.
        assert_eq!(one_line("SELECT 'it''s  x'\n FROM t", 100), "SELECT 'it''s  x' FROM t");
        // A backquoted MySQL name keeps its spaces.
        assert_eq!(one_line("SELECT `a  b`", 100), "SELECT `a  b`");
        // Cut inside a quote: the ellipsis still ends the cell.
        assert_eq!(one_line("'abc  def'", 4), "'abc…");
        // Characters, not bytes.
        assert_eq!(one_line("ünïcödé", 3), "ünï…");
        assert_eq!(one_line("", 10), "");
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
        }
    }

    #[test]
    fn a_failure_shows_its_first_line_and_copies_all_of_it() {
        let error = "relation \"ordres\" does not exist\nLINE 1: SELECT * FROM ordres".to_string();
        let grid = ActivityGrid { entries: vec![entry(Origin::User, Err(error.clone())), entry(Origin::Internal, Ok("3 rows".into()))] };
        assert_eq!(ActivityGrid::result_text(&grid.entries[0]), "relation \"ordres\" does not exist");
        assert_eq!(grid.copy_text(0, 6), error, "Copy takes the whole error");
        assert_eq!(grid.copy_text(1, 6), "3 rows");
        // The statement copies as it was sent, not folded.
        assert_eq!(grid.copy_text(0, 4), "SELECT *\n  FROM orders");
        assert_eq!(statement_cell(&grid.entries[0]), ("SELECT * FROM orders".to_string(), None));
        assert_eq!((grid.copy_text(0, 1).as_str(), grid.copy_text(1, 1).as_str()), ("You", "Jnana"));
        assert_eq!(grid.copy_text(0, 2), "shop");
        assert_eq!(grid.copy_text(0, 3), "", "no session id known");
        assert_eq!(grid.copy_text(0, 5), jnana_db::fmt::duration(std::time::Duration::from_millis(12)));
        // A row past the end copies nothing.
        assert_eq!(grid.copy_text(9, 4), "");
    }

    #[test]
    fn the_pid_cell_tags_the_connections_outside_the_pool() {
        let entry = |lane, pid: Option<&str>| ActivityEntry {
            at: chrono::Local::now(),
            connection: "nfs-prod".into(),
            connection_id: None,
            seq: 1,
            origin: Origin::Internal,
            sql: "SELECT 1".into(),
            elapsed: std::time::Duration::ZERO,
            status: Ok("1 row".into()),
            session: None,
            lane,
            pid: pid.map(str::to_string),
            binds: None,
            engine: Some(Engine::Postgres),
            agent: None,
        };
        assert_eq!(pid_cell(&entry(Some(Lane::Query), Some("25398"))), ("pid 25398".into(), None, "Query connection"));
        let (pid, tag, title) = pid_cell(&entry(Some(Lane::Ui), Some("25366")));
        assert_eq!((pid.as_str(), tag), ("pid 25366", Some("UI")));
        assert_eq!(title, "The app’s own connection for schema browsing and completion");
        assert_eq!(pid_cell(&entry(Some(Lane::Cancel), Some("25370"))).1, Some("Cancel"));
        // The connection's own lines before a session id is known: no pid.
        assert_eq!(pid_cell(&entry(None, None)).0, "");
        assert_eq!(ActivityGrid { entries: vec![entry(Some(Lane::Ui), Some("25366"))] }.copy_text(0, 3), "pid 25366 UI");
    }
}
