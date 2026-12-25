//! Drawing a tab's Activity (phase 29, board `result-activity`): the blocks
//! of [`super::log`] as `LogBlock`s, oldest first and the newest at the
//! bottom, its commands (go to the statement, copy, show Jnana's own reads)
//! and ⌘F over its statements. It has no prompt and takes no input. Blocks
//! far out of view are spacers and their grids wait, so a long log stays
//! cheap; a first look builds the newest blocks and measures the older ones
//! over the next frames. Colours are made once a statement. It follows new
//! blocks only from its foot, as the Terminal does. `JNANA_TIMING` logs the
//! switch to it, every draw with what brought it, and frame gaps.
//!
//! Not here: what the log holds ([`super::log`]), the view that draws this
//! only when it has to ([`super::log_view`]), the block itself
//! (`jnana_ui::system`), the grid (`crate::mounted`), the tab row
//! (`output_ui`, `table_tab`), the Agent panel.

use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, DismissEvent, Entity, Focusable as _, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px, rems,
};
use jnana_activity::OpenActivityQuery;
use jnana_activity::groups::{self, Own};
use jnana_db::{ActivityEntry, Engine, Origin, ResultSet, fmt};
use jnana_terminal::block::step_selection;
use jnana_terminal::{NextBlock, OpenBlockMenu, PrevBlock};
use jnana_ui::actions::{CancelRun, CopyCell, CopyRow, FindInResults, RESULTS_CONTEXT};
use jnana_ui::sql_hl::Styles;
use jnana_ui::system::{
    AgentTrigger, LogActor, LogBlock, MarkKind, NoteTone, RowReveal, TxnEnding, UNIT_EDGE, UNIT_ROW, WhoMark, fold_in_place, follows, offscreen_spacers,
    spacer, sql_type,
};
use jnana_ui::{AppIcon, AppPrefs, IconButton};

use super::log::{Block, BlockText, KEPT_ENTRIES, KEPT_ROWS, Key, KeptResult};
use super::not_sent::{NotSentRow, RowKind};
use super::{OpenMenu, QueryTab, empty_state};
use crate::formats::{FormatOptions, ResultRows, TextFormat};

/// Rows a result shows in Activity before its "Show all" line (the user's:
/// five, where the Terminal shows ten).
const ROWS_SHOWN: usize = 5;
const REVEAL: RowReveal = RowReveal { limit: ROWS_SHOWN, cap: KEPT_ROWS };
/// Grids made in one frame at most for blocks not on screen: each costs far
/// more than its block. Those on screen are made at once.
const GRIDS_PER_FRAME: usize = 2;
/// The newest blocks a first look builds: a screenful and more.
const TAIL: usize = 16;
/// The newest blocks whose grids count as on screen before any has bounds.
const SCREEN: usize = 5;
/// Older blocks measured in one frame after that.
const BACKFILL: usize = 8;

/// Whether `JNANA_TIMING` is set.
pub(super) fn timing_on() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("JNANA_TIMING").is_some_and(|v| !v.is_empty()))
}

#[cfg(test)]
thread_local! {
    /// Frames Activity's spacers asked for on this test's thread.
    pub(super) static SPACER_FRAMES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn millis(since: Instant) -> f64 {
    since.elapsed().as_secs_f64() * 1000.
}

/// ⌘F over the log's statements.
pub(super) struct Find {
    input: Entity<InputState>,
    /// Which match is shown, from 0.
    current: usize,
    _subscription: Subscription,
}

impl Find {
    /// What the bar and the match choice are drawn from.
    pub(super) fn facts(&self, cx: &gpui_kit::App) -> (usize, String) {
        (self.current, self.input.read(cx).value().to_string())
    }
}

/// The text of the first `rows` rows of a kept result.
fn text_of(result: &KeptResult, rows: usize, format: TextFormat, options: &FormatOptions) -> String {
    kept_rows(result, rows).render(format, options)
}

/// The first `rows` rows of a kept result.
fn kept_rows(result: &KeptResult, rows: usize) -> ResultRows {
    let width = result.columns.len().max(1);
    let rows = rows.min(result.cells.len() / width);
    let cells = Arc::new(result.cells[..rows * result.columns.len()].to_vec());
    ResultRows::new(result.columns.clone(), cells, Arc::new((0..rows).collect()))
}

/// Says so when a copied result holds markers for values.
fn say_not_shown(told: Option<String>, window: &mut Window, cx: &mut App) {
    if let Some(told) = told {
        let words = gpui_kit::SharedString::from(format!("Copied, with {told}."));
        window.push_notification(gpui_kit::component::notification::Notification::warning(words), cx);
    }
}

impl QueryTab {
    /// Whether the block of entry `seq` shows a grid it has not got yet.
    fn wants_log_grid(&self, seq: u64) -> bool {
        !self.log.grids.contains_key(&seq) && !self.log.raw.contains(&seq) && self.log.results.get(&seq).is_some_and(|r| !r.columns.is_empty())
    }

    /// How far a block was from what shows, by last frame's bounds (0 on
    /// screen); `None` for a block not drawn yet.
    fn log_distance(&self, key: &Key) -> Option<f32> {
        let (_, item) = self.log.items.iter().find(|(k, _)| k == key)?;
        let b = self.log.scroll.bounds_for_item(*item)?;
        let (view, shift) = (self.log.scroll.bounds(), self.log.scroll.offset().y);
        Some(f32::from(view.top() - (b.bottom() + shift)).max(f32::from(b.top() + shift - view.bottom())).max(0.))
    }

    /// Colours new statements as they are logged, so the switch to Activity
    /// finds them made (the first also compiles the highlighter). The newest
    /// screenful alone: a long script's others are coloured when drawn.
    pub(super) fn colour_logged(&self, fresh: &[ActivityEntry], cx: &App) {
        let engine = self.engine(cx);
        for e in fresh.iter().rev().filter(|e| e.origin != Origin::Internal).take(TAIL) {
            if let Some(engine) = e.engine.or(engine) {
                self.log_styles(&self.block_text(e).sql, engine, cx);
            }
        }
    }

    /// `sql`'s colours and whether it only reads, made once.
    fn log_styles(&self, sql: &SharedString, engine: Engine, cx: &App) -> (Rc<Styles>, bool) {
        let theme = cx.theme();
        let themed = Arc::as_ptr(&theme.highlight_theme) as *const () as usize;
        let key = (engine, sql.clone());
        let mut cache = self.log.styles.borrow_mut();
        if cache.0 != themed || cache.1.len() > 2 * KEPT_ENTRIES {
            *cache = (themed, Default::default());
        }
        cache
            .1
            .entry(key)
            .or_insert_with(|| {
                #[cfg(test)]
                self.log.work.styled.set(self.log.work.styled.get() + 1);
                let styles = Rc::new(jnana_terminal::statement_styles(sql, engine, theme));
                (styles, engine.dialect().statement_kind(sql) == crate::StatementKind::Read)
            })
            .clone()
    }

    /// A chosen block's kept rows, as the tab copies results.
    fn log_result_text(&self, seq: u64) -> Option<(String, Option<String>)> {
        let result = self.log.results.get(&seq).filter(|r| !r.columns.is_empty())?;
        let options = FormatOptions { header: self.copy_header, ..FormatOptions::default() };
        let rows = kept_rows(result, result.cells.len() / result.columns.len());
        Some((rows.render(self.copy_format, &options), rows.not_shown(self.copy_format)))
    }

    /// An entry's words for its block and menu, made the first time.
    fn block_text(&self, e: &ActivityEntry) -> Rc<BlockText> {
        let mut texts = self.log.texts.borrow_mut();
        let text = texts.entry(e.seq).or_insert_with(|| {
            Rc::new(BlockText {
                sql: e.sql.clone().into(),
                name: e.name.clone().map(SharedString::from),
                copied: e.copied_sql().into(),
                literal: e.literal_sql().map(SharedString::from),
            })
        });
        text.clone()
    }

    /// The grid's spoken name for `shown` rows, made when they change.
    fn grid_said(&self, seq: u64, result: &KeptResult, shown: usize, there: bool) -> SharedString {
        let mut words = self.log.words.borrow_mut();
        let kept = words.entry(seq).or_default();
        if let Some((rows, made, said)) = &kept.said
            && (*rows, *made) == (shown, there)
        {
            return said.clone();
        }
        let total = result.total;
        let what = if shown < total { format!("first {shown} of {total} rows") } else { format!("{total} row{}", if total == 1 { "" } else { "s" }) };
        let names = result.columns.iter().map(|c| c.name.to_string()).collect::<Vec<_>>().join(", ");
        let loading = if there { "" } else { " loading" };
        let said = SharedString::from(format!("Result grid{loading}, {what}, columns {names}"));
        kept.said = Some((shown, there, said.clone()));
        said
    }

    /// The first `shown` rows as a text table's lines, formatted once.
    fn raw_lines(&self, seq: u64, result: &KeptResult, shown: usize) -> Rc<[SharedString]> {
        let mut words = self.log.words.borrow_mut();
        let kept = words.entry(seq).or_default();
        if let Some((rows, lines)) = &kept.raw
            && *rows == shown
        {
            return lines.clone();
        }
        let text = text_of(result, shown, TextFormat::TextTable, &FormatOptions::default());
        let lines: Rc<[SharedString]> = text.lines().map(|l| SharedString::from(l.to_string())).collect();
        kept.raw = Some((shown, lines.clone()));
        lines
    }

    /// The height a block not built yet is guessed to have: its rows of the
    /// block's, so that it does not jump when it is built (a wrapped line, an
    /// error or a second note can still add to it).
    pub(super) fn log_estimate(&self, block: &Block, rem: Pixels, cx: &App) -> Pixels {
        let row = rem * UNIT_ROW;
        // The statement's lines, the lines over them (an agent's reason, why
        // one wasn't sent) and the client's one line under them.
        let (lines, above, result, said) = match block {
            Block::Entry(e) => {
                let result = self.log.results.get(&e.seq).filter(|r| !r.columns.is_empty());
                let reason = e.agent.as_ref().is_some_and(|a| a.reason.is_some());
                (e.sql.lines().count(), usize::from(reason), result, result.is_none() && e.origin != Origin::Internal)
            }
            Block::Reads(_) => (0, 0, None, false),
            Block::Unsent { row, .. } => (row.statement.as_ref().map_or(0, |s| s.lines().count()), 1, None, false),
        };
        // The hairline and the space in it, then the head.
        let frame = px(1.) + rem * (2. * UNIT_EDGE) + row;
        // The grid's header and first rows, and the result's last line.
        let grid = result.map_or(px(0.), |r| {
            let rows = r.cells.len() / r.columns.len();
            let none = if rows == 0 { row } else { px(0.) };
            crate::mounted::estimated_height(rows.min(ROWS_SHOWN), cx) + none + row
        });
        frame + row * (above + usize::from(said)) as f32 + sql_type(cx).1 * lines as f32 + grid
    }

    /// The blocks' keys that hold `query` in their statement, in order.
    fn log_matches(&self, query: &str, show_reads: bool) -> Vec<(usize, Key)> {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return Vec::new();
        }
        self.log
            .blocks(&self.not_sent, show_reads)
            .iter()
            .enumerate()
            .filter(|(_, b)| {
                let sql = match b {
                    Block::Entry(e) => Some(e.sql.as_str()),
                    Block::Reads(_) => None,
                    Block::Unsent { row, .. } => row.statement.as_ref().map(|s| s.as_ref()),
                };
                sql.is_some_and(|s| s.to_lowercase().contains(&query))
            })
            .map(|(ix, b)| (ix, b.key()))
            .collect()
    }

    pub(super) fn open_log_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.log.find.is_none() {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("Find in Activity"));
            let subscription = cx.subscribe_in(&input, window, |this, _, event: &InputEvent, _, cx| match event {
                InputEvent::Change => this.step_log_find(None, cx),
                InputEvent::PressEnter { shift, .. } => this.step_log_find(Some(!shift), cx),
                _ => {}
            });
            self.log.find = Some(Find { input, current: 0, _subscription: subscription });
        }
        if let Some(find) = &self.log.find {
            find.input.focus_handle(cx).focus(window, cx);
        }
        cx.notify();
    }

    pub(super) fn close_log_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.log.find = None;
        self.log.focus.focus(window, cx);
        cx.notify();
    }

    /// ⌘↑ / ⌘↓: the block before or after, chosen and scrolled to as in a
    /// terminal (from none, the newest; ⌘↓ onto the newest goes to the foot).
    fn step_log_block(&mut self, up: bool, cx: &mut Context<Self>) {
        let at = self.log.selected.as_ref().and_then(|chosen| self.log.items.iter().position(|(key, _)| key == chosen));
        let Some(ix) = step_selection(at, self.log.items.len(), up) else { return };
        self.log.selected = Some(self.log.items[ix].0.clone());
        if !up && ix + 1 == self.log.items.len() {
            self.log.to_foot();
        } else {
            self.log.to_block(ix);
        }
        cx.notify();
    }

    /// ↵ or Shift+F10 with the log itself focused: the chosen block's menu,
    /// under the block, as a right-click opens it.
    fn open_log_block_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = self.log.selected.as_ref();
        let ix = chosen.and_then(|chosen| self.log.items.iter().position(|(key, _)| key == chosen));
        let (true, Some(ix), Some(commands)) = (self.log.focus.is_focused(window), ix, self.log.commands.clone()) else {
            // A grid's or the find field's own ↵.
            cx.propagate();
            return;
        };
        let menu = PopupMenu::build(window, cx, move |menu, window, cx| commands(menu, window, cx));
        menu.focus_handle(cx).focus(window, cx);
        let subscription = cx.subscribe_in(&menu, window, |this, _, _: &DismissEvent, window, cx| {
            this.context_menu = None;
            this.log.focus.focus(window, cx);
            cx.notify();
        });
        let position = self.log.scroll.bounds_for_item(ix).map(|b| gpui_kit::point(b.left() + rems(2.).to_pixels(window.rem_size()), b.bottom())).unwrap_or_default();
        self.context_menu = Some(OpenMenu { menu, position, _subscription: subscription });
        cx.notify();
    }

    /// Chooses the first match (`None`), else the next or previous one.
    fn step_log_find(&mut self, forward: Option<bool>, cx: &mut Context<Self>) {
        let Some(find) = &self.log.find else { return };
        let query = find.input.read(cx).value().to_string();
        let matches = self.log_matches(&query, AppPrefs::global(cx).is_show_internal());
        let current = match (forward, matches.len()) {
            (_, 0) | (None, _) => 0,
            (Some(true), n) => (find.current + 1) % n,
            (Some(false), n) => (find.current + n - 1) % n,
        };
        if let Some((ix, key)) = matches.get(current) {
            self.log.selected = Some(key.clone());
            self.log.to_block(*ix);
        }
        if let Some(find) = &mut self.log.find {
            find.current = current;
        }
        cx.notify();
    }

    fn render_log_find(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let find = self.log.find.as_ref()?;
        let query = find.input.read(cx).value().to_string();
        let found = self.log_matches(&query, AppPrefs::global(cx).is_show_internal()).len();
        let count = match (query.trim().is_empty(), found) {
            (true, _) => String::new(),
            (false, 0) => "No matches".to_string(),
            (false, n) => format!("{} of {n}", find.current.min(n - 1) + 1),
        };
        let theme = cx.theme();
        Some(
            h_flex()
                .flex_none()
                .gap_2()
                .items_center()
                .px_4()
                .py_1()
                .border_b_1()
                .border_color(theme.border)
                .child(div().w(rems(20.)).child(Input::new(&find.input).xsmall()))
                .child(div().id("activity-find-count").test_support().text_xs().text_color(theme.muted_foreground).child(SharedString::from(count)))
                .child(IconButton::new("activity-find-close", AppIcon::Close, "Close find").on_click(cx.listener(|this, _, window, cx| this.close_log_find(window, cx))))
                .into_any_element(),
        )
    }

    /// ⌘C: the chosen block's statement.
    fn copy_log_statement(&mut self, cx: &mut Context<Self>) {
        let show_reads = AppPrefs::global(cx).is_show_internal();
        let text = self.log.blocks(&self.not_sent, show_reads).into_iter().find(|b| Some(b.key()) == self.log.selected).and_then(|b| match b {
            Block::Entry(e) => Some(e.copied_sql()),
            Block::Reads(list) => Some(list.iter().map(|e| e.sql.clone()).collect::<Vec<_>>().join("\n")),
            Block::Unsent { row, .. } => row.statement.as_ref().map(|s| s.to_string()),
        });
        if let Some(text) = text {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    /// "Go to statement": where it is in the editor (a table tab: the bar's
    /// query), else where the shell finds it. Never runs it.
    fn go_to_logged(&mut self, sql: &str, name: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_table_tab() {
            self.select_result_tab(1, window, cx);
            return;
        }
        let text = self.sql(cx);
        let wanted = sql.trim().trim_end_matches(';').trim_end();
        match text.find(wanted).filter(|_| !wanted.is_empty()) {
            Some(at) => {
                let start = text[..at].matches('\n').count() + 1;
                let end = start + wanted.matches('\n').count();
                self.reveal_lines(start, end, window, cx);
            }
            None => window.dispatch_action(Box::new(OpenActivityQuery { connection: self.connection(cx), sql: sql.to_string(), name, run: false }), cx),
        }
    }

    /// One logged statement.
    fn entry_block(&self, e: &ActivityEntry, text: &BlockText, engine: Option<Engine>, colour: bool, cx: &Context<Self>) -> LogBlock {
        let seq = e.seq;
        let id = SharedString::from(format!("log-{seq}"));
        let engine = e.engine.or(engine);
        let mut block = LogBlock::new(id.clone(), text.sql.clone()).row_limit(ROWS_SHOWN);
        // A block built only to be measured has no colours to make.
        let known = engine.filter(|_| colour).map(|engine| self.log_styles(&text.sql, engine, cx));
        if let Some((styles, _)) = &known {
            block = block.styles(styles.clone());
        } else if !colour {
            block = block.styles(Default::default());
        }
        let mut notes: Vec<String> = Vec::new();
        if let Some(agent) = &e.agent {
            let name = agent.agent_name.as_ref().unwrap_or(&agent.name).to_string();
            let details = jnana_ui::agent_details(format!("log-agent-{seq}"), &name, cx).trigger(AgentTrigger::Mark);
            block = block.by(LogActor::Agent(name.clone().into())).who(WhoMark::new(SharedString::from(format!("log-{seq}-who")), name.clone(), details));
            if let Some(reason) = &agent.reason {
                block = block.reason(reason.to_string());
            }
            if let Some(code) = &agent.code {
                notes.push(format!("{name}, step {}", code.step));
            }
        } else if e.origin == Origin::Internal {
            block = block.by(LogActor::Jnana).name(Own::heading_for(e));
        }
        if let Some(name) = &text.name {
            block = block.name(name.clone());
        }
        block = block
            .finished(e.at.format("%H:%M:%S").to_string())
            .took(fmt::duration(e.elapsed));
        let ending = self.txn_ending_of(e);
        let unknown = matches!(e.note, Some((jnana_db::NoteTone::Unknown, _)));
        let read = known.is_some_and(|k| k.1);
        block = if groups::cancelled(e) {
            block.outcome(MarkKind::NotRun, groups::stopped_label(e.cancelled_by.as_ref()))
        } else if unknown || ending == Some(TxnEnding::Unknown) {
            block.outcome(MarkKind::Failed, "Outcome unknown")
        } else if e.status.is_err() {
            block.outcome(MarkKind::Failed, "Failed")
        } else {
            match ending {
                Some(TxnEnding::Committed) => block.outcome(MarkKind::Committed, "Committed"),
                Some(TxnEnding::RolledBack | TxnEnding::RolledBackByYou) => {
                    notes.push("Rolled back with its transaction".to_string());
                    block.outcome(MarkKind::RolledBack, "Rolled back")
                }
                _ if read => block.outcome(MarkKind::Read, "Read"),
                _ if e.txn.is_some() => block.outcome(MarkKind::InTransaction, "In transaction"),
                // DDL the database commits itself, and what can't run in a
                // transaction. Nothing autocommits: the log holds only this
                // run of Jnana, so no older row needs the old word.
                _ if e.origin != Origin::Internal && engine.is_some_and(|x| jnana_db::gate::takes_effect_at_once(&e.sql, x).is_some()) => {
                    block.outcome(MarkKind::Committed, "Committed at once")
                }
                _ => block.outcome(MarkKind::Ran, "Ran"),
            }
        };
        if let Some((_, note)) = &e.note {
            notes.push(note.clone());
        }
        if !notes.is_empty() {
            block = block.note(notes.join(" · "));
        }
        // The server's words first, as it said them.
        for line in jnana_activity::notice_lines(e) {
            block = block.line(line);
        }
        let errors = jnana_activity::error_lines(e);
        if errors.is_empty() {
            if let Err(error) = &e.status {
                for line in error.trim().lines() {
                    block = block.line(line.to_string());
                }
            }
        } else {
            for line in errors {
                block = block.error_line(line);
            }
        }
        match self.log.results.get(&seq).filter(|r| !r.columns.is_empty()) {
            Some(result) => {
                // A CALL: how many it returned, over the one kept here.
                if result.sets > 1 {
                    block = block.line(format!("{} results; the first is shown here.", result.sets));
                }
                block = self.with_result(block, seq, result, cx);
            }
            None if e.status.is_ok() && e.origin != Origin::Internal => {
                let said = groups::result_full(e);
                if !said.is_empty() {
                    block = block.line(said);
                }
            }
            None => {}
        }
        block
    }

    /// The result bar and the grid (or its text), five rows until opened.
    fn with_result(&self, mut block: LogBlock, seq: u64, result: &KeptResult, cx: &Context<Self>) -> LogBlock {
        let total = result.total;
        let kept = result.cells.len() / result.columns.len();
        let opened = self.log.opened.contains(&seq);
        let raw = self.log.raw.contains(&seq);
        let shown = REVEAL.drawn(opened).min(kept);
        let tab = cx.weak_entity();
        block = block.rows(total, raw, move |ix, _, cx| {
            _ = tab.update(cx, |this, cx| {
                if ix == 1 {
                    this.log.raw.insert(seq);
                } else {
                    this.log.raw.remove(&seq);
                }
                cx.notify();
            });
        });
        if raw {
            for line in self.raw_lines(seq, result, shown).iter() {
                block = block.raw_line(line.clone());
            }
        } else if let Some(grid) = self.log.grids.get(&seq) {
            let (height, grew) = grid.height(shown, cx);
            if grew {
                self.log.refit.set(true);
            }
            block = block.grid(self.grid_said(seq, result, shown, true), height, grid.element());
        } else {
            // Its turn comes in a frame or two: its box is held.
            block = block.grid(self.grid_said(seq, result, shown, false), crate::mounted::estimated_height(shown, cx), div());
        }
        if !opened {
            let tab = cx.weak_entity();
            block = block.row_cap(kept).show_all(total, !raw, move |_, _, cx| {
                _ = tab.update(cx, |this, cx| this.open_log_result(seq, cx));
            });
            if self.log.folded == Some(seq) {
                block = block.show_all_focus(&self.log.fold_focus);
            }
        } else {
            let (foot, bar) = (cx.weak_entity(), cx.weak_entity());
            block = block
                .show_less(move |_, window, cx| {
                    _ = foot.update(cx, |this, cx| this.fold_log_result(seq, true, window, cx));
                })
                .show_less_from_bar(move |_, window, cx| {
                    _ = bar.update(cx, |this, cx| this.fold_log_result(seq, false, window, cx));
                });
            if total > kept {
                block = block.capped(format!("Showing the first {kept} of {total} rows; the other {} are not kept here.", total - kept));
            }
        }
        block
    }

    /// Every kept row of the result of statement `seq`.
    fn open_log_result(&mut self, seq: u64, cx: &mut Context<Self>) {
        self.log.opened.insert(seq);
        self.log.grids.remove(&seq);
        cx.notify();
    }

    /// The result back to its first rows. From its foot (or the menu) a head
    /// above the view comes to the top; from its bar nothing scrolls. The
    /// kept rows stay, and nothing runs.
    fn fold_log_result(&mut self, seq: u64, from_foot: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.log.opened.remove(&seq);
        self.log.grids.remove(&seq);
        self.log.folded = Some(seq);
        self.log.hold();
        fold_in_place(&self.log.scroll, &self.log.items, &Key::Entry(seq), &mut self.log.seen.borrow_mut(), from_foot, &self.log.fold_focus, window, cx);
        cx.notify();
    }

    /// Jnana's own statements, folded.
    fn reads_block(&self, list: &[&ActivityEntry]) -> LogBlock {
        let first = list[0];
        let n = list.len();
        let last = list[n - 1];
        LogBlock::new(SharedString::from(format!("log-{}", first.seq)), "")
            .by(LogActor::Jnana)
            .name(Own::heading_for(first))
            .note(format!("{n} statement{}, hidden", if n == 1 { "" } else { "s" }))
            .finished(last.at.format("%H:%M:%S").to_string())
            .outcome(MarkKind::Ran, "Ran")
    }

    /// A row of the tab's own: what was never sent, or a transaction's end.
    fn unsent_block(&self, row: &NotSentRow, current: Option<usize>, id: SharedString, engine: Option<Engine>, colour: bool, cx: &Context<Self>) -> LogBlock {
        let sql = row.statement.clone().unwrap_or_default();
        let mut block = LogBlock::new(id, sql.clone()).by(LogActor::Jnana).name(row.title.clone()).finished(row.at.clone());
        if !colour {
            block = block.styles(Default::default());
        } else if let Some(engine) = engine.filter(|_| !sql.is_empty()) {
            block = block.styles(self.log_styles(&sql, engine, cx).0);
        }
        if !row.sentence.is_empty() {
            block = block.note(row.sentence.clone());
        }
        block = match row.kind {
            RowKind::Txn(TxnEnding::Committed) => block.outcome(MarkKind::Committed, "Committed"),
            RowKind::Txn(TxnEnding::RolledBack | TxnEnding::RolledBackByYou) => block.outcome(MarkKind::RolledBack, "Rolled back"),
            RowKind::Txn(TxnEnding::Unknown) => block.outcome(MarkKind::Failed, "Outcome unknown"),
            RowKind::NotSent => {
                let word = if row.not_run { "Not run" } else { "Not sent" };
                let kind = match row.tone {
                    NoteTone::Error => MarkKind::Failed,
                    NoteTone::Warning => MarkKind::Refused,
                    NoteTone::Info => MarkKind::NotRun,
                };
                block.unsent().outcome(kind, word)
            }
        };
        // Offered only for the newest run's rows.
        if let (Some(act), Some(ix)) = (row.act, current) {
            let (id, _, label) = act.parts();
            let tab = cx.weak_entity();
            block = block.offer(format!("{id}-{ix}"), label, move |_, window, cx| {
                _ = tab.update(cx, |this, cx| this.reconnect(act.runs_again(), window, cx));
            });
        }
        block
    }

    /// A block's commands (its right-click menu). `literal` is a bound
    /// statement written with its values.
    fn with_actions(&self, mut block: LogBlock, text: Rc<BlockText>, seq: Option<u64>, cx: &Context<Self>) -> LogBlock {
        if text.copied.is_empty() {
            return block;
        }
        let tab = cx.weak_entity();
        let of = text.clone();
        block = block.action("Go to statement", move |_, window, cx| {
            _ = tab.update(cx, |this, cx| this.go_to_logged(&of.sql, of.name.as_ref().map(|n| n.to_string()), window, cx));
        });
        let of = text.clone();
        block = block.action("Copy statement", move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(of.copied.to_string())));
        if text.literal.is_some() {
            let of = text.clone();
            block = block.action("Copy as literal SQL", move |_, _, cx| {
                if let Some(literal) = &of.literal {
                    cx.write_to_clipboard(ClipboardItem::new_string(literal.to_string()));
                }
            });
        }
        let Some(result) = seq.and_then(|seq| self.log.results.get(&seq)).filter(|r| !r.columns.is_empty()) else { return block };
        let kept = result.cells.len() / result.columns.len();
        let (label_result, label_both): (SharedString, SharedString) = if result.total > kept {
            (format!("Copy first {kept} rows").into(), format!("Copy statement and first {kept} rows").into())
        } else {
            ("Copy result".into(), "Copy both".into())
        };
        // The rows' text is made when asked for, not every frame.
        let seq = seq.unwrap_or_default();
        let (one, two) = (cx.weak_entity(), cx.weak_entity());
        // Opening and folding the result, after the copies: only where there
        // is something to fold.
        let fold = (result.total > ROWS_SHOWN).then(|| (self.log.opened.contains(&seq), cx.weak_entity()));
        let block = block
            .action(label_result, move |_, window, cx| {
                if let Some((rows, told)) = one.upgrade().and_then(|tab| tab.read(cx).log_result_text(seq)) {
                    cx.write_to_clipboard(ClipboardItem::new_string(rows));
                    say_not_shown(told, window, cx);
                }
            })
            .action(label_both, move |_, window, cx| {
                if let Some((rows, told)) = two.upgrade().and_then(|tab| tab.read(cx).log_result_text(seq)) {
                    cx.write_to_clipboard(ClipboardItem::new_string(format!("{}\n\n{rows}", text.copied)));
                    say_not_shown(told, window, cx);
                }
            });
        match fold {
            None => block,
            Some((true, tab)) => block.action("Show less", move |_, window, cx| {
                _ = tab.update(cx, |this, cx| this.fold_log_result(seq, true, window, cx));
            }),
            Some((false, tab)) => block.action("Show all rows", move |_, _, cx| {
                _ = tab.update(cx, |this, cx| this.open_log_result(seq, cx));
            }),
        }
    }

    /// The tab's Activity, in the place of a result.
    /// Called by its own view ([`super::log_view`]), whose `renders`-th
    /// draw this is, for the reason `why`.
    pub(super) fn render_log(&mut self, renders: usize, why: &str, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let began = Instant::now();
        let timed = timing_on();
        if let Some(gap) = self.log.drew_at.replace(began).map(|at| at.elapsed())
            && timed
            && self.log.switched.is_none()
            && (40..500).contains(&gap.as_millis())
        {
            ::log::warn!("activity frame gap {} ms", gap.as_millis());
        }
        self.sync_log(cx);
        let show_reads = AppPrefs::global(cx).is_show_internal();
        let engine = self.engine(cx);
        let rem = window.rem_size();
        // From the foot, the view stays at the foot as blocks arrive and
        // grow; scrolled up to read, it stays put (the Terminal's rule).
        let aimed = std::mem::take(&mut self.log.aimed);
        let following = !aimed && follows(self.log.scroll.offset().y, self.log.scroll.max_offset().y, rems(0.1333).to_pixels(rem));
        if following {
            self.log.scroll.scroll_to_bottom();
        }
        // Built once a draw. It borrows the entries and rows alone, so the
        // log's other fields change while it is held.
        let blocks = Block::list(&self.log.entries, &self.log.past, &self.log.reads_open, &self.not_sent, show_reads);
        let keys: Vec<Key> = blocks.iter().map(Block::key).collect();
        let mut spacers = offscreen_spacers(&self.log.scroll, &self.log.items, &self.log.seen.borrow(), &[keys.last().cloned(), self.log.selected.clone()]);
        self.log.seen.borrow_mut().clear();
        // Blocks never built: the older ones of a first look stand in at a
        // guessed height, and are built a few a frame to learn the real one
        // (only from the foot, where a height changing above moves nothing).
        let had: std::collections::HashSet<&Key> = match keys.iter().all(|k| self.log.measured.contains(k)) {
            true => Default::default(),
            false => self.log.items.iter().map(|(k, _)| k).collect(),
        };
        let mut measuring = std::collections::HashSet::new();
        let mut unmeasured = 0;
        for (ix, key) in keys.iter().enumerate().rev() {
            if self.log.measured.contains(key) || self.log.selected.as_ref() == Some(key) {
                continue;
            }
            if !had.contains(key) {
                if ix + TAIL < keys.len() {
                    spacers.insert(key.clone(), self.log_estimate(&blocks[ix], rem, cx));
                    unmeasured += 1;
                }
            } else if following && spacers.contains_key(key) {
                if measuring.len() < BACKFILL {
                    spacers.remove(key);
                    measuring.insert(key.clone());
                } else {
                    unmeasured += 1;
                }
            }
        }
        drop(had);
        if unmeasured > 0 && following {
            self.log.refit.set(true);
        }
        let mut wanted: Vec<(bool, f32, usize, u64)> = keys
            .iter()
            .zip(&blocks)
            .enumerate()
            .filter(|(_, (key, _))| !spacers.contains_key(*key) && !measuring.contains(*key))
            .filter_map(|(ix, (key, block))| {
                let Block::Entry(e) = block else { return None };
                let seq = Some(e.seq).filter(|seq| self.wants_log_grid(*seq))?;
                let away = self.log_distance(key);
                let shown = away == Some(0.) || (following && ix + SCREEN >= keys.len());
                Some((shown, away.unwrap_or(0.), ix, seq))
            })
            .collect();
        // On screen first, then the nearest; among equals, the newest.
        wanted.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.total_cmp(&b.1)).then(b.2.cmp(&a.2)));
        let mounted_before = self.log.mounts;
        let mut mounted_on_screen = false;
        // Every grid on screen now, and the first few of the others; the
        // rest come in the frames that follow.
        let mut others = 0;
        for (shown, _, _, seq) in wanted {
            if !shown {
                others += 1;
                if others > GRIDS_PER_FRAME {
                    self.log.refit.set(true);
                    continue;
                }
            }
            let Some(r) = self.log.results.get(&seq) else { continue };
            let rows = REVEAL.drawn(self.log.opened.contains(&seq)).min(r.cells.len() / r.columns.len());
            let rows = ResultSet { columns: r.columns.clone(), cells: r.cells[..rows * r.columns.len()].to_vec(), truncated: false };
            let grid = crate::mounted_grid(rows, window, cx);
            self.log.grids.insert(seq, grid);
            self.log.mounts += 1;
            mounted_on_screen |= shown;
        }
        // Whether a new grid holds its rows is known once it has painted:
        // one more frame, as nothing else redraws the log for it. One made
        // out of sight can wait for the next frame anyway.
        if mounted_on_screen {
            self.log.refit.set(true);
        }
        self.log.measured.extend(keys.iter().filter(|k| !spacers.contains_key(*k)).cloned());
        self.log.items = keys.iter().cloned().zip(0..).collect();
        let (total, spaced) = (keys.len(), spacers.len());
        let mut drawn_blocks: Vec<AnyElement> = Vec::new();
        let mut past = 0;
        let mut commands = None;
        for (block, key) in blocks.iter().zip(&keys) {
            if let Some(height) = spacers.get(key) {
                if matches!(block, Block::Unsent { current: None, .. }) {
                    past += 1;
                }
                let id = SharedString::from(match key {
                    Key::Entry(seq) | Key::Reads(seq) => format!("activity-spacer-{seq}"),
                    Key::Unsent(anchor, row) => format!("activity-spacer-{anchor}-{row}"),
                });
                // A spacer found on screen redraws the log's own view.
                drawn_blocks.push(spacer(id, key.clone(), *height, &self.log.scroll, &self.log.seen, window.current_view(), |_| {
                    #[cfg(test)]
                    SPACER_FRAMES.with(|n| n.set(n.get() + 1));
                }));
                continue;
            }
            let selected = self.log.selected.as_ref() == Some(key);
            let colour = !measuring.contains(key);
            let drawn = match block {
                Block::Entry(e) => {
                    let text = self.block_text(e);
                    let drawn = self.entry_block(e, &text, engine, colour, cx);
                    self.with_actions(drawn, text, Some(e.seq), cx)
                }
                Block::Reads(list) => {
                    let drawn = self.reads_block(list);
                    let seqs: Vec<u64> = list.iter().map(|e| e.seq).collect();
                    let tab = cx.weak_entity();
                    drawn.action("Show them", move |_, _, cx| {
                        _ = tab.update(cx, |this, cx| {
                            this.log.reads_open.extend(seqs.iter().copied());
                            cx.notify();
                        });
                    })
                }
                Block::Unsent { row, current } => {
                    let id = match current {
                        Some(ix) => format!("log-unsent-{ix}"),
                        None => {
                            past += 1;
                            format!("log-past-{}", past - 1)
                        }
                    };
                    let drawn = self.unsent_block(row, *current, id.into(), engine, colour, cx);
                    let sql = row.statement.clone().unwrap_or_default();
                    let text = BlockText { sql: sql.clone(), name: None, copied: sql, literal: None };
                    self.with_actions(drawn, Rc::new(text), None, cx)
                }
            };
            if selected {
                commands = drawn.command_menu();
            }
            let tab = cx.weak_entity();
            let key = key.clone();
            drawn_blocks.push(
                drawn
                    .selected(selected)
                    .on_select(move |_, _, cx| {
                        _ = tab.update(cx, |this, cx| {
                            this.log.selected = Some(key.clone());
                            cx.notify();
                        });
                    })
                    .into_any_element(),
            );
        }
        self.log.commands = commands;
        #[cfg(test)]
        {
            self.log.work.built = total - spaced;
        }
        // A grid found its rows past its box, or waits its turn: another
        // frame draws it.
        if self.log.refit.replace(false) {
            #[cfg(test)]
            {
                self.log.work.refits += 1;
            }
            window.request_animation_frame();
        }
        if timed {
            let mounted = self.log.mounts - mounted_before;
            let what = format!(
                "{} of {total} blocks built ({} only to measure), {mounted} grids made, {} held",
                total - spaced,
                measuring.len(),
                self.log.grids.len(),
            );
            if let Some(switched) = self.log.switched.take() {
                ::log::warn!("activity switch: first frame began {:.0} ms after the switch, built in {:.0} ms: {what}", (began - switched).as_secs_f64() * 1000., millis(began));
                window.on_next_frame(move |_, _| ::log::warn!("activity switch: that frame was done {:.0} ms after the switch", millis(switched)));
            } else {
                ::log::warn!("activity render {renders}, {why}: built in {:.0} ms: {what}", millis(began));
            }
        }
        let body = if drawn_blocks.is_empty() {
            empty_state("activity-empty", AppIcon::Activity, jnana_ui::system::Tone::Muted, "Nothing has run in this tab yet.").into_any_element()
        } else {
            let scroll = self.log.scroll.clone();
            div()
                .relative()
                .size_full()
                .child(
                    v_flex()
                        .id("activity-log-scroll")
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(&scroll)
                        .children(drawn_blocks),
                )
                .child(div().absolute().inset_0().child(Scrollbar::vertical(&scroll)))
                .into_any_element()
        };
        #[cfg(test)]
        {
            self.log.work.spent += began.elapsed();
        }
        v_flex()
            .id("activity-log")
            .test_support()
            .key_context(RESULTS_CONTEXT)
            .track_focus(&self.log.focus)
            .size_full()
            .min_h_0()
            .on_action(cx.listener(|this, _: &CopyCell, _, cx| this.copy_log_statement(cx)))
            // The menu bar's Edit › Copy (phase 30), grey with nothing chosen.
            .when(self.log.selected.is_some(), |d| d.on_action(cx.listener(|this, _: &gpui_kit::component::input::Copy, _, cx| this.copy_log_statement(cx))))
            .on_action(cx.listener(|this, _: &CopyRow, _, cx| this.copy_log_statement(cx)))
            .on_action(cx.listener(|this, _: &PrevBlock, _, cx| this.step_log_block(true, cx)))
            .on_action(cx.listener(|this, _: &NextBlock, _, cx| this.step_log_block(false, cx)))
            .on_action(cx.listener(|this, _: &OpenBlockMenu, window, cx| this.open_log_block_menu(window, cx)))
            .on_action(cx.listener(|this, _: &FindInResults, window, cx| this.open_log_find(window, cx)))
            .on_action(cx.listener(|this, action: &CancelRun, window, cx| {
                if this.log.find.is_some() {
                    this.close_log_find(window, cx);
                } else {
                    this.on_cancel(action, window, cx);
                }
            }))
            .children(self.render_log_find(cx))
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }
}
