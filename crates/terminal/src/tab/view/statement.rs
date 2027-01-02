//! A block's query: its lines in the SQL palette with Jnana's notes, folded
//! when it is long (board `terminal-long-query`) and opened or folded again.
//!
//! Only the lines in sight are built and laid out, of an opened one by runs
//! (`jnana_ui::system::LinesInSight`), and the whole text is copied, counted
//! and coloured only when it changes. The result of the same block is
//! `result_grid.rs`'s.
//!
//! Not here: the rule of what folds and how the lines and their fold line are
//! drawn (`jnana_ui::system`: `StatementFold`, `StatementLines`,
//! `ShowAllLine`), which line an error names (`messages::failed_line`).

use std::cell::RefCell;

use gpui_kit::{FocusHandle, Window};
use jnana_ui::system::{ShowAllLine, StatementFold, fold_in_place};

use super::*;

/// Of one line of a folded query, this many rows' worth of characters are
/// built: twice what folds.
const SHOWN_CHARS_ROWS: usize = 32;

/// A block's query as drawn, made once and kept while what it is made from
/// stands: a frame only compares that, and neither copies nor counts the text.
pub(in crate::tab) struct QueryText {
    input: String,
    joined: Vec<block::JoinedLine>,
    added: Option<(Vec<String>, Option<bool>)>,
    finished: Option<chrono::DateTime<chrono::Local>>,
    /// The input with Jnana's notes after their lines.
    text: String,
    /// The characters of each line as typed: not the blank ends or the lines
    /// Jnana noted after them (a joined COMMIT).
    own: Vec<usize>,
    /// Its colours, with the theme's they were made in.
    styles: RefCell<Option<(usize, Rc<SqlStyles>)>>,
}

impl QueryText {
    fn of(block: &Block) -> Self {
        let lines: Vec<&str> = block.input.split('\n').collect();
        let mut end = lines.len();
        while end > 1 && (lines[end - 1].trim().is_empty() || block.line_note(lines[end - 1]).is_some()) {
            end -= 1;
        }
        Self {
            input: block.input.clone(),
            joined: block.joined.clone(),
            added: block.agent.as_ref().map(|a| (a.added.clone(), a.autocommit)),
            finished: block.finished,
            text: block.input_with_notes(),
            own: lines[..end].iter().map(|line| line.chars().count()).collect(),
            styles: RefCell::default(),
        }
    }

    fn stands(&self, block: &Block) -> bool {
        self.input == block.input
            && self.joined == block.joined
            && self.added.as_ref().map(|(lines, auto)| (lines, *auto)) == block.agent.as_ref().map(|a| (&a.added, a.autocommit))
            && self.finished == block.finished
    }
}

impl TerminalTab {
    fn query_text(&self, block: &Block) -> Rc<QueryText> {
        let mut kept = self.statement_shown.borrow_mut();
        if let Some(shown) = kept.get(&block.id).filter(|shown| shown.stands(block)) {
            return shown.clone();
        }
        let shown = Rc::new(QueryText::of(block));
        kept.insert(block.id, shown.clone());
        shown
    }

    /// How block's query folds at the transcript's width; `None`: shown whole,
    /// as a short one is, and one the user is asked to decide on.
    pub(super) fn statement_fold(&self, block: &Block) -> Option<StatementFold> {
        if self.pending_confirm().is_some_and(|(id, ..)| id == block.id) {
            return None;
        }
        StatementFold::of(self.query_text(block).own.iter().copied(), self.statement_room, block.error_line)
    }

    /// What the block's menu offers for its query: `Some(true)` "Show fewer
    /// lines", `Some(false)` "Show all lines", `None` neither.
    pub(super) fn statement_offer(&self, block: &Block) -> Option<bool> {
        self.statement_fold(block).map(|_| self.open_statements.contains(&block.id))
    }

    fn statement_focus(&self, id: u64, cx: &App) -> FocusHandle {
        self.statement_focus.borrow_mut().entry(id).or_insert_with(|| cx.focus_handle()).clone()
    }

    /// The whole query of block `id`, in place: what stands at the top of the
    /// view stays there, also at the transcript's foot.
    pub(super) fn open_statement(&mut self, id: u64, cx: &mut Context<Self>) {
        self.open_statements.insert(id);
        self.scroll_aimed = true;
        cx.notify();
    }

    /// Block `id`'s query back to its first lines. From its foot (or the
    /// menu) a head above the view comes to the top; the keyboard goes to
    /// "Show all". Nothing runs.
    pub(super) fn fold_statement(&mut self, id: u64, from_foot: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.open_statements.remove(&id);
        self.scroll_aimed = true;
        let line = self.statement_focus(id, cx);
        fold_in_place(&self.scroll, &self.block_items, &id, &mut self.spacers_seen.borrow_mut(), from_foot, &line, window, cx);
        cx.notify();
    }

    /// The query: mono 14/22 in the SQL palette, a faint ❯ before its first
    /// line, further lines indented two characters. `txn`: the block's
    /// transaction state, for its Autocommit line.
    pub(super) fn statement_lines(&self, block: &Block, txn: Option<block::TxnState>, cx: &Context<Self>) -> StatementLines {
        let theme = cx.theme();
        let id = block.id;
        let fold = self.statement_fold(block);
        let open = self.open_statements.contains(&id);
        // Canvas P8, P12–P14, P25, TX4, WR4: a line that isn't one of the
        // statements as typed (a joined BEGIN or end, a line Jnana added for
        // an agent: the COMMIT after an allowed write) ends with a
        // `-- who · when` comment. Sent on purpose (typed, the Commit bar,
        // the agent's own): highlighted SQL, the comment italic. Sent by
        // Jnana on its own: the whole line faded.
        let mut typed = block.input.split('\n');
        let shown = self.query_text(block);
        let styles = {
            let theme_id = Arc::as_ptr(&theme.highlight_theme) as *const () as usize;
            let mut kept = shown.styles.borrow_mut();
            match &*kept {
                Some((of, styles)) if *of == theme_id => styles.clone(),
                _ => {
                    let styles = self.sql_styles(&shown.text, theme);
                    *kept = Some((theme_id, styles.clone()));
                    styles
                }
            }
        };
        // Jnana's noted lines come after these and are never cut.
        let fold_lines = shown.own.len();
        // A very long query shown whole builds the runs in sight alone; the
        // find bar scrolls to matches, so it has them all.
        let whole = (open || fold.is_none()) && self.search.is_none() && !self.draw_all_blocks;
        let sight = whole
            .then(|| self.statement_sight.borrow_mut().entry(id).or_default().frame(id, fold_lines, self.statement_width, &self.scroll, cx.entity_id(), cx))
            .flatten();
        let mut offset = 0;
        let comment = HighlightStyle { color: Some(syntax(theme, "comment", theme.muted_foreground)), font_style: Some(FontStyle::Italic), ..Default::default() };
        let mut rows: Vec<StatementRow> = shown
            .text
            .split('\n')
            .enumerate()
            .map(|(li, text)| {
                let typed = typed.next();
                let mut range = offset..offset + text.len();
                offset = range.end + 1;
                // Behind the fold: its place, and nothing built for it.
                if !open && fold.is_some_and(|fold| !fold.draws(li)) || sight.as_ref().is_some_and(|s| li < fold_lines && s.skips(li)) {
                    return StatementRow::Faded(String::new());
                }
                #[cfg(test)]
                self.statement_rows_built.set(self.statement_rows_built.get() + 1);
                let note = typed.and_then(|line| block.line_note(line));
                if note.as_ref().is_some_and(block::LineNote::faded) {
                    return StatementRow::Faded(text.to_string());
                }
                // An endless line behind the fold is cut well past what shows,
                // so it is never shaped whole.
                let text = match text.char_indices().nth(self.statement_room * SHOWN_CHARS_ROWS) {
                    Some((cut, _)) if !open && fold.is_some_and(|fold| li < fold_lines) => {
                        range.end = range.start + cut;
                        &text[..cut]
                    }
                    _ => text,
                };
                let text = if text.is_empty() { " ".to_string() } else { text.to_string() };
                // A denied statement (never sent): struck through, muted.
                if block.denied {
                    return StatementRow::Struck(text);
                }
                let mut highlights = highlight::slice(&styles, range);
                if let Some(n) = &note {
                    let tail = block::line_comment(&n.note).len();
                    let at = text.len().saturating_sub(tail);
                    highlights = highlight::overlay(&highlights, &[at..text.len()], comment);
                }
                // Each line wraps at the body's edge, hanging under its own
                // text after its lead (QA pass 2 narrow; pass 4 N2 at every
                // width).
                StatementRow::Typed { text, highlights }
            })
            .collect();
        // Board AN8: a statement the agent asked you to run says so, faded,
        // above its Autocommit line. Not in its SQL either.
        if let Some(note) = block.assisted_note() {
            rows.push(StatementRow::Comment { id: ("terminal-assisted-note", id as usize).into(), said: Some(note.clone().into()), text: note.into() });
        }
        // C2 (the user's call): a write the session autocommitted ends with
        // a faded comment-only line where a joined COMMIT would be: no
        // COMMIT was sent, so only the comment shows. Not in its SQL.
        if let Some(note) = block.autocommit_note(txn, self.block_writes(block)) {
            rows.push(StatementRow::Comment { id: ("terminal-autocommit-note", id as usize).into(), said: None, text: note.into() });
        }
        let mut lines = StatementLines::new(rows);
        if let Some(sight) = sight {
            lines = lines.in_sight(sight);
        }
        let Some(fold) = fold else { return lines };
        let focus = self.statement_focus(id, cx);
        let tab = cx.weak_entity();
        if open {
            let less = ShowAllLine::less(SharedString::from(format!("terminal-block-statement-less-{id}")), fold.show_less_words(), move |_, window, cx| {
                cx.stop_propagation();
                _ = tab.update(cx, |t, cx| t.fold_statement(id, true, window, cx));
            });
            lines.opened(fold, less.focus(&focus))
        } else {
            let all = ShowAllLine::new(SharedString::from(format!("terminal-block-statement-all-{id}")), fold.show_all_words(), move |_, _, cx| {
                // Not a click on the transcript: the keyboard stays.
                cx.stop_propagation();
                _ = tab.update(cx, |t, cx| t.open_statement(id, cx));
            });
            lines.folded(fold, all.focus(&focus))
        }
    }
}
