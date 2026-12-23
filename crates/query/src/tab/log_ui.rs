//! Drawing a tab's Activity (phase 29, board `result-activity`): the blocks
//! of [`super::log`] as `LogBlock`s, oldest first and the newest at the
//! bottom, its commands (go to the statement, copy, show Jnana's own reads)
//! and ⌘F over its statements. It has no prompt and takes no input. Blocks
//! far out of view are spacers and their grids wait, so a long log stays
//! cheap; it follows new blocks only from its foot, as the Terminal does.
//!
//! Not here: what the log holds ([`super::log`]), the block itself
//! (`jnana_ui::system`), the grid (`crate::mounted`), the tab row
//! (`output_ui`, `table_tab`), the Agent panel.

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, ClipboardItem, Context, Entity, Focusable as _, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, rems,
};
use jnana_activity::OpenActivityQuery;
use jnana_activity::groups::{self, Own};
use jnana_db::{ActivityEntry, Engine, Origin, ResultSet, fmt};
use jnana_ui::actions::{CancelRun, CopyCell, CopyRow, FindInResults, RESULTS_CONTEXT};
use jnana_ui::system::{AgentTrigger, LogActor, LogBlock, MarkKind, NoteTone, RowReveal, TxnEnding, WhoMark, follows, offscreen_spacers, spacer};
use jnana_ui::{AppIcon, AppPrefs, IconButton};

use super::log::{Block, KEPT_ROWS, Key, KeptResult};
use super::not_sent::{NotSentRow, RowKind};
use super::{QueryTab, empty_state};
use crate::formats::{FormatOptions, ResultRows, TextFormat};

/// Rows a result shows in Activity before its "Show all" line (the user's:
/// five, where the Terminal shows ten).
const ROWS_SHOWN: usize = 5;
const REVEAL: RowReveal = RowReveal { limit: ROWS_SHOWN, cap: KEPT_ROWS };
/// Grids made in one frame at most: each costs far more than its block.
const GRIDS_PER_FRAME: usize = 2;

/// ⌘F over the log's statements.
pub(super) struct Find {
    input: Entity<InputState>,
    /// Which match is shown, from 0.
    current: usize,
    _subscription: Subscription,
}

/// The text of the first `rows` rows of a kept result.
fn text_of(result: &KeptResult, rows: usize, format: TextFormat, options: &FormatOptions) -> String {
    let width = result.columns.len().max(1);
    let rows = rows.min(result.cells.len() / width);
    let cells = Arc::new(result.cells[..rows * result.columns.len()].to_vec());
    ResultRows::new(result.columns.clone(), cells, Arc::new((0..rows).collect())).render(format, options)
}

impl QueryTab {
    /// Whether the block of entry `seq` shows a grid it has not got yet.
    fn wants_log_grid(&self, seq: u64) -> bool {
        !self.log.grids.contains_key(&seq) && !self.log.raw.contains(&seq) && self.log.results.get(&seq).is_some_and(|r| !r.columns.is_empty())
    }

    /// How far a block was from what shows, by last frame's bounds (0 on
    /// screen, and for a block not drawn yet).
    fn log_distance(&self, key: &Key) -> f32 {
        let Some((_, item)) = self.log.items.iter().find(|(k, _)| k == key) else { return 0. };
        let Some(b) = self.log.scroll.bounds_for_item(*item) else { return 0. };
        let (view, shift) = (self.log.scroll.bounds(), self.log.scroll.offset().y);
        f32::from(view.top() - (b.bottom() + shift)).max(f32::from(b.top() + shift - view.bottom())).max(0.)
    }

    /// Makes the first few grids of `wanted` (nearest the view first); the
    /// rest come in the frames that follow.
    fn mount_log_grids(&mut self, wanted: Vec<u64>, window: &mut Window, cx: &mut Context<Self>) {
        if wanted.len() > GRIDS_PER_FRAME {
            self.log.refit.set(true);
        }
        for seq in wanted.into_iter().take(GRIDS_PER_FRAME) {
            let Some(r) = self.log.results.get(&seq) else { continue };
            let rows = REVEAL.drawn(self.log.opened.contains(&seq)).min(r.cells.len() / r.columns.len());
            let rows = ResultSet { columns: r.columns.clone(), cells: r.cells[..rows * r.columns.len()].to_vec(), truncated: false };
            let grid = crate::mounted_grid(rows, window, cx);
            self.log.grids.insert(seq, grid);
        }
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
            self.log.aimed = true;
            self.log.scroll.scroll_to_item(*ix);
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
    fn entry_block(&self, e: &ActivityEntry, engine: Option<Engine>, rem: Pixels, cx: &Context<Self>) -> LogBlock {
        let seq = e.seq;
        let id = SharedString::from(format!("log-{seq}"));
        let engine = e.engine.or(engine);
        let mut block = LogBlock::new(id.clone(), e.sql.clone()).row_limit(ROWS_SHOWN);
        if let Some(engine) = engine {
            block = block.styles(Rc::new(jnana_terminal::statement_styles(&e.sql, engine, cx.theme())));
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
        if let Some(name) = &e.name {
            block = block.name(name.clone());
        }
        block = block
            .finished(e.at.format("%H:%M:%S").to_string())
            .took(fmt::duration(e.elapsed));
        let ending = self.txn_ending_of(e);
        let unknown = matches!(e.note, Some((jnana_db::NoteTone::Unknown, _)));
        let read = engine.is_some_and(|engine| engine.dialect().statement_kind(&e.sql) == crate::StatementKind::Read);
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
                _ if e.origin == Origin::Internal => block.outcome(MarkKind::Ran, "Ran"),
                _ => block.outcome(MarkKind::Autocommitted, "Autocommitted"),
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
            Some(result) => block = self.with_result(block, seq, result, rem, cx),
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
    fn with_result(&self, mut block: LogBlock, seq: u64, result: &KeptResult, rem: Pixels, cx: &Context<Self>) -> LogBlock {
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
            for line in text_of(result, shown, TextFormat::TextTable, &FormatOptions::default()).lines() {
                block = block.raw_line(line.to_string());
            }
        } else {
            let what = if shown < total { format!("first {shown} of {total} rows") } else { format!("{total} row{}", if total == 1 { "" } else { "s" }) };
            let names = result.columns.iter().map(|c| c.name.to_string()).collect::<Vec<_>>().join(", ");
            if let Some(grid) = self.log.grids.get(&seq) {
                let (height, grew) = grid.height(shown);
                if grew {
                    self.log.refit.set(true);
                }
                block = block.grid(format!("Result grid, {what}, columns {names}"), height, grid.element());
            } else {
                // Its turn comes in a frame or two: its box is held.
                block = block.grid(format!("Result grid loading, {what}, columns {names}"), crate::mounted::estimated_height(shown, rem), div());
            }
        }
        if !opened {
            let tab = cx.weak_entity();
            block = block.show_all(total, !raw, move |_, _, cx| {
                _ = tab.update(cx, |this, cx| {
                    this.log.opened.insert(seq);
                    this.log.grids.remove(&seq);
                    cx.notify();
                });
            });
        } else if total > kept {
            block = block.capped(format!("Showing the first {kept} of {total} rows; the other {} are not kept here.", total - kept));
        }
        block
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
    fn unsent_block(&self, row: &NotSentRow, current: Option<usize>, id: SharedString, engine: Option<Engine>, cx: &Context<Self>) -> LogBlock {
        let sql = row.statement.clone().unwrap_or_default();
        let mut block = LogBlock::new(id, sql.clone()).by(LogActor::Jnana).name(row.title.clone()).finished(row.at.clone());
        if let Some(engine) = engine.filter(|_| !sql.is_empty()) {
            block = block.styles(Rc::new(jnana_terminal::statement_styles(&sql, engine, cx.theme())));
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

    /// The chosen block's commands. `literal` is a bound statement written
    /// with its values.
    #[allow(clippy::too_many_arguments)]
    fn with_actions(&self, mut block: LogBlock, sql: String, name: Option<String>, copied: String, literal: Option<String>, seq: Option<u64>, cx: &Context<Self>) -> LogBlock {
        if copied.is_empty() {
            return block;
        }
        let tab = cx.weak_entity();
        block = block.action("activity-go", "Go to statement", move |_, window, cx| {
            _ = tab.update(cx, |this, cx| this.go_to_logged(&sql, name.clone(), window, cx));
        });
        let statement = copied.clone();
        block = block.action("activity-copy-statement", "Copy statement", move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(statement.clone())));
        if let Some(literal) = literal {
            block = block.action("activity-copy-literal", "Copy as literal SQL", move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(literal.clone())));
        }
        let Some(result) = seq.and_then(|seq| self.log.results.get(&seq)).filter(|r| !r.columns.is_empty()) else { return block };
        let options = FormatOptions { header: self.copy_header, ..FormatOptions::default() };
        let kept = result.cells.len() / result.columns.len();
        let rows = text_of(result, kept, self.copy_format, &options);
        let (label_result, label_both) = if result.total > kept {
            (format!("Copy first {kept} rows"), format!("Copy statement and first {kept} rows"))
        } else {
            ("Copy result".to_string(), "Copy both".to_string())
        };
        let both = format!("{copied}\n\n{rows}");
        block
            .action("activity-copy-result", label_result, move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(rows.clone())))
            .action("activity-copy-both", label_both, move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(both.clone())))
    }

    /// The tab's Activity, in the place of a result.
    pub(super) fn render_log(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.sync_log(cx);
        let show_reads = AppPrefs::global(cx).is_show_internal();
        let engine = self.engine(cx);
        let rem = window.rem_size();
        // From the foot, the view stays at the foot as blocks arrive and
        // grow; scrolled up to read, it stays put (the Terminal's rule).
        if !std::mem::take(&mut self.log.aimed) && follows(self.log.scroll.offset().y, self.log.scroll.max_offset().y, rems(0.1333).to_pixels(rem)) {
            self.log.scroll.scroll_to_bottom();
        }
        let (keys, seqs): (Vec<Key>, Vec<Option<u64>>) = self
            .log
            .blocks(&self.not_sent, show_reads)
            .iter()
            .map(|b| (b.key(), if let Block::Entry(e) = b { Some(e.seq) } else { None }))
            .unzip();
        let spacers = offscreen_spacers(&self.log.scroll, &self.log.items, &self.log.seen.borrow(), &[keys.last().cloned(), self.log.selected.clone()]);
        self.log.seen.borrow_mut().clear();
        let mut wanted: Vec<(f32, usize, u64)> = keys
            .iter()
            .zip(&seqs)
            .enumerate()
            .filter(|(_, (key, _))| !spacers.contains_key(*key))
            .filter_map(|(ix, (key, seq))| seq.filter(|seq| self.wants_log_grid(*seq)).map(|seq| (self.log_distance(key), ix, seq)))
            .collect();
        // Nearest the view first; among equals, the newest.
        wanted.sort_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)));
        self.mount_log_grids(wanted.into_iter().map(|w| w.2).collect(), window, cx);
        self.log.items = keys.into_iter().zip(0..).collect();
        let mut blocks: Vec<AnyElement> = Vec::new();
        let mut past = 0;
        for block in self.log.blocks(&self.not_sent, show_reads) {
            let key = block.key();
            if let Some(height) = spacers.get(&key) {
                if matches!(block, Block::Unsent { current: None, .. }) {
                    past += 1;
                }
                let id = SharedString::from(match &key {
                    Key::Entry(seq) | Key::Reads(seq) => format!("activity-spacer-{seq}"),
                    Key::Unsent(anchor, row) => format!("activity-spacer-{anchor}-{row}"),
                });
                blocks.push(spacer(id, key, *height, &self.log.scroll, &self.log.seen, cx.entity_id(), |_| {}));
                continue;
            }
            let selected = self.log.selected.as_ref() == Some(&key);
            let drawn = match &block {
                Block::Entry(e) => {
                    let drawn = self.entry_block(e, engine, rem, cx);
                    if selected { self.with_actions(drawn, e.sql.clone(), e.name.clone(), e.copied_sql(), e.literal_sql(), Some(e.seq), cx) } else { drawn }
                }
                Block::Reads(list) => {
                    let drawn = self.reads_block(list);
                    let seqs: Vec<u64> = list.iter().map(|e| e.seq).collect();
                    let tab = cx.weak_entity();
                    drawn.action("activity-show-reads", "Show them", move |_, _, cx| {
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
                    let drawn = self.unsent_block(row, *current, id.into(), engine, cx);
                    let sql = row.statement.as_ref().map(|s| s.to_string()).unwrap_or_default();
                    if selected { self.with_actions(drawn, sql.clone(), None, sql, None, None, cx) } else { drawn }
                }
            };
            let tab = cx.weak_entity();
            blocks.push(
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
        // A grid found its rows past its box, or waits its turn: another
        // frame draws it.
        if self.log.refit.replace(false) {
            window.request_animation_frame();
        }
        let body = if blocks.is_empty() {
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
                        .children(blocks),
                )
                .child(div().absolute().inset_0().child(Scrollbar::vertical(&scroll)))
                .into_any_element()
        };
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
