//! The prompt's input handling: setting and reading the typed text, ↵ and
//! new lines, Tab completion, submitting, ↑/↓ recall, Esc and ⌃C, ⌘L,
//! stepping through the blocks with ⌘↑/⌘↓, keeping the view at the foot,
//! and ⌃R history search.
//!
//! Not here: how the prompt is drawn (`view.rs`), the suggestion list
//! (`suggest_ui.rs`), the offline hold on ↵ (`offline.rs`), and what a
//! submitted input becomes (`launch.rs`).

use super::*;

impl TerminalTab {
    pub(super) fn set_input(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        // Text Jnana puts in the prompt gets no suggestions until you type.
        self.clear_suggestions(cx);
        let line = text.split('\n').count().saturating_sub(1);
        let character = text.rsplit('\n').next().map_or(0, |l| l.encode_utf16().count());
        self.editor.update(cx, |e, cx| {
            e.set_value(text.to_string(), window, cx);
            e.set_cursor_position(Position { line: line as u32, character: character as u32 }, window, cx);
        });
        cx.notify();
    }

    pub(super) fn completion_open(&self, cx: &App) -> bool {
        self.editor.read(cx).completion_menu_state().open
    }

    pub(super) fn on_submit(&mut self, _: &crate::Submit, window: &mut Window, cx: &mut Context<Self>) {
        if self.completion_open(cx) {
            cx.propagate();
            return;
        }
        // An agent's statement is in the prompt and the keyboard wasn't put
        // on it since: this ↵ was meant for something else. Not even a line
        // break.
        if self.ask_unarmed(window, cx) {
            return;
        }
        // Enter runs what is typed, never a suggestion (phase 13c).
        self.suggest_key(crate::suggest::Key::Enter, window, cx);
        self.clear_suggestions(cx);
        let text = self.input(cx);
        // Not connected (opening, reconnecting, down): SQL doesn't run and
        // stays in the prompt; a line under it says why (client commands
        // such as \q still work). QA Run 12 (1): checked before the
        // statement's completeness, so ↵ on `select 1` while it opens says
        // why instead of becoming a silent newline (canvas "terminal not
        // connected", decision 4).
        if !text.trim().is_empty() && !offline::client_only(&text) && self.hold_submit(cx) {
            return;
        }
        if self.console.completeness(&text) == Completeness::NeedMore {
            self.editor.update(cx, |e, cx| e.insert("\n", window, cx));
            return;
        }
        if self.hold_while_running(&text, cx) {
            return;
        }
        self.submit(&text, window, cx);
    }

    /// QA Run 12 (continued), item 5: ↵ on a complete statement while a
    /// statement runs here never vanishes. It stays in the prompt and one
    /// line under it says who is running what and what to do (the session
    /// runs one statement at a time). Whether it was held.
    pub(super) fn hold_while_running(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.running.as_ref().map(|r| r.block) else {
            self.busy_note = None;
            return false;
        };
        if text.trim().is_empty() {
            return false;
        }
        let who = self.blocks.iter().find(|b| b.id == id).and_then(|b| b.agent.as_ref()).map(|a| {
            self.identity.agent.as_ref().map(|i| i.name.to_string()).filter(|n| !n.is_empty()).unwrap_or_else(|| a.name.clone())
        });
        self.busy_note = Some(offline::busy_text(who.as_deref()));
        cx.notify();
        true
    }

    pub(super) fn on_new_line(&mut self, _: &crate::NewLine, window: &mut Window, cx: &mut Context<Self>) {
        self.editor.update(cx, |e, cx| e.insert("\n", window, cx));
    }

    /// ⇥: with the menu open, takes the highlighted item (as ↵ does); else
    /// completes the word at the cursor: one candidate is inserted, several
    /// fill in their common prefix and open the menu. Never inserts spaces.
    pub(super) fn on_complete(&mut self, _: &crate::Complete, window: &mut Window, cx: &mut Context<Self>) {
        if self.completion_open(cx) {
            window.dispatch_action(Box::new(gpui_kit::component::input::Enter { secondary: false, shift: false }), cx);
            return;
        }
        // SQL: one word of the grey text, or the chosen row (phase 13c).
        // File paths and client commands: today's Tab.
        if self.suggest_key(crate::suggest::Key::Tab, window, cx) {
            return;
        }
        self.complete_at_cursor(window, cx);
    }

    /// Tab's completion at the cursor (see [`Self::on_complete`]).
    pub fn complete_at_cursor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (text, cursor) = {
            let e = self.editor.read(cx);
            (e.text().to_string(), e.cursor())
        };
        let cursor = cursor.min(text.len());
        let (start, candidates) = crate::complete::candidates(self, &text[..cursor], true, cx);
        let inserts: Vec<String> = candidates.into_iter().map(|c| c.insert).collect();
        let (replace, menu) = match crate::complete::tab_action(&text[start..cursor], &inserts) {
            crate::complete::TabAction::Nothing => return,
            crate::complete::TabAction::Complete(word) => (Some(word), false),
            crate::complete::TabAction::Menu(prefix) => (prefix, true),
        };
        if let Some(word) = replace {
            let new_text = format!("{}{word}{}", &text[..start], &text[cursor..]);
            let at = &new_text[..start + word.len()];
            let line = at.matches('\n').count() as u32;
            let character = at.rsplit('\n').next().map_or(0, |l| l.encode_utf16().count()) as u32;
            self.editor.update(cx, |e, cx| {
                e.set_value(new_text, window, cx);
                e.set_cursor_position(Position { line, character }, window, cx);
            });
        }
        if menu {
            self.editor.update(cx, |e, cx| e.show_completions(window, cx));
        }
        cx.notify();
    }

    /// Runs `text` as typed at the prompt (the prompt is cleared).
    pub fn submit(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        if text.trim().is_empty() || self.running.is_some() || self.held {
            return;
        }
        self.busy_note = None;
        // The user may type in an agent's terminal (phase 9); what an ask
        // put in the prompt runs as assisted.
        self.take_ask_for_submit(text);
        // A question still open is left, and says so (it used to vanish
        // with no answer, which the agent's run read as Run anyway).
        self.dismiss_confirm_by(ConfirmBy::OtherRun, cx);
        // ↑ brings back the SQL only; the name stays with the run.
        self.recall.push(&names::strip_names(text));
        self.set_input("", window, cx);
        self.launch(text.trim_end().to_string(), window, cx);
    }

    /// Puts `text` in the prompt as if typed, cursor at its end, and focuses
    /// the prompt (the automation driver, debug builds).
    pub fn type_input(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.set_input(text, window, cx);
        self.focus_prompt(window, cx);
    }

    /// What ↵ does at the prompt: runs a complete input, else starts a new
    /// line (the automation driver, debug builds).
    pub fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input(cx);
        // Not connected (opening, reconnecting, down): SQL doesn't run and
        // stays in the prompt; a line under it says why (client commands
        // such as \q still work). QA Run 12 (1): checked before the
        // statement's completeness, so ↵ on `select 1` while it opens says
        // why instead of becoming a silent newline (canvas "terminal not
        // connected", decision 4).
        if !text.trim().is_empty() && !offline::client_only(&text) && self.hold_submit(cx) {
            return;
        }
        if self.console.completeness(&text) == Completeness::NeedMore {
            self.editor.update(cx, |e, cx| e.insert("\n", window, cx));
            return;
        }
        if self.hold_while_running(&text, cx) {
            return;
        }
        self.submit(&text, window, cx);
    }

    pub(super) fn on_history_up(&mut self, _: &crate::HistoryUp, window: &mut Window, cx: &mut Context<Self>) {
        // The list opens upward: ↑ chooses from it while it shows.
        if !self.completion_open(cx) && self.suggest_key(crate::suggest::Key::Up, window, cx) {
            return;
        }
        let at_first_line = self.editor.read(cx).cursor_position().line == 0;
        if self.completion_open(cx) || !(self.input(cx).trim().is_empty() || self.recall.is_stepping() && at_first_line) {
            cx.propagate();
            return;
        }
        if let Some(text) = self.recall.older().map(str::to_string) {
            self.set_input(&text, window, cx);
        }
    }

    pub(super) fn on_history_down(&mut self, _: &crate::HistoryDown, window: &mut Window, cx: &mut Context<Self>) {
        if !self.completion_open(cx) && self.suggest_key(crate::suggest::Key::Down, window, cx) {
            return;
        }
        let text = self.input(cx);
        let last_line = self.editor.read(cx).cursor_position().line as usize >= text.split('\n').count().saturating_sub(1);
        if self.completion_open(cx) || !self.recall.is_stepping() || !last_line {
            cx.propagate();
            return;
        }
        if let Some(text) = self.recall.newer().map(str::to_string) {
            self.set_input(&text, window, cx);
        }
    }

    /// Esc / ⌃C: stop the run; else close what is open; else clear the input.
    pub(super) fn on_interrupt(&mut self, _: &crate::Interrupt, window: &mut Window, cx: &mut Context<Self>) {
        // Run 8: an Esc that closes something (a menu, the find bar, a
        // rename, a dialog, the write card) closes only that; a run is
        // cancelled only when nothing is open in its tab.
        if self.close_open_surface(window, cx) {
            return;
        }
        if self.running.is_some() {
            self.cancel(cx);
        } else if self.agent_send_pending() {
            // An agent's statement allowed and not sent yet: Esc keeps it
            // back.
            self.halt_agent_send();
            cx.notify();
        } else if self.stop_opening(cx) {
            // QA Run 12 (4): Esc while its connection opens (an agent's
            // open_terminal waiting on it): stopped at once, and the
            // agent's wait ends with why.
        } else if !self.completion_open(cx)
            // ⌃C with prompt text selected copies it (below), never dismisses.
            && self.editor.read(cx).selected_text().to_string().is_empty()
            && self.suggest_key(crate::suggest::Key::Escape, window, cx)
        {
            // Unchoose the row, hide the list, then clear the grey text.
        } else if self.cancel_rename(cx) {
            self.focus_prompt(window, cx);
        } else if self.sheet.as_ref().is_some_and(|s| s.confirm.is_some()) {
            // The reset dialog's Cancel (Esc).
            self.cancel_reset(cx);
        } else if self.confirm.is_some() {
            self.dismiss_confirm_by(ConfirmBy::Esc, cx);
        } else if self.collab.ask.is_some() {
            // Board AN7: Esc does nothing on the Run box (there is no
            // Don't run: leaving it is the no).
        } else if self.search.take().is_some() || self.copy_menu.take().is_some() {
            self.focus_prompt(window, cx);
            cx.notify();
        } else if !self.editor.read(cx).selected_text().to_string().is_empty() || self.completion_open(cx) {
            cx.propagate();
        } else if !self.input(cx).is_empty() {
            self.recall.reset();
            self.set_input("", window, cx);
        } else if self.selected.take().is_some() {
            cx.notify();
        } else {
            cx.propagate();
        }
    }

    /// What Esc closes before it may cancel a run: the block's copy menu,
    /// the find bar, a rename, the reset dialog, Jnana's question, the
    /// write card (its Deny, only while the keyboard is on the card: an Esc
    /// from elsewhere was meant for something else). Whether one was open
    /// (and is now closed).
    pub(super) fn close_open_surface(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.copy_menu.take().is_some() || self.search.take().is_some() {
            self.focus_prompt(window, cx);
            cx.notify();
        } else if self.cancel_rename(cx) {
            self.focus_prompt(window, cx);
        } else if self.sheet.as_ref().is_some_and(|s| s.confirm.is_some()) {
            self.cancel_reset(cx);
        } else if self.running.is_some() && self.confirm.is_some() {
            self.dismiss_confirm_by(ConfirmBy::Esc, cx);
        } else if self.collab.approval.is_some() && self.card_focus.has_focus(window, cx) {
            self.answer_approval(false, cx);
        } else {
            return false;
        }
        true
    }

    pub(super) fn on_clear(&mut self, _: &crate::ClearBlocks, _: &mut Window, cx: &mut Context<Self>) {
        self.clear(cx);
    }

    /// ⌘L: forget the blocks (a running one stays).
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.blocks.retain(Block::is_running);
        self.open_statements.retain(|id| self.blocks.iter().any(|b| b.id == *id));
        self.statement_focus.borrow_mut().retain(|id, _| self.blocks.iter().any(|b| b.id == *id));
        self.selected = None;
        self.save(cx);
        cx.notify();
    }

    pub(super) fn on_prev_block(&mut self, _: &crate::PrevBlock, _: &mut Window, cx: &mut Context<Self>) {
        self.step_block(true, cx);
    }

    pub(super) fn on_next_block(&mut self, _: &crate::NextBlock, _: &mut Window, cx: &mut Context<Self>) {
        self.step_block(false, cx);
    }

    pub fn step_block(&mut self, up: bool, cx: &mut Context<Self>) {
        self.selected = block::step_selection(self.selected, self.blocks.len(), up);
        match self.selected {
            // ⌘↓ onto the last block also brings the prompt under it into
            // view (phase 18, 13).
            Some(ix) if !up && ix + 1 == self.blocks.len() => self.reveal_foot(),
            Some(ix) => self.aim_at_block(ix),
            None => {}
        }
        cx.notify();
    }

    /// Block `id`'s result surface's sideways scroll (kept across frames).
    pub(crate) fn result_scroll(&self, id: u64) -> ScrollHandle {
        self.result_scrolls.borrow_mut().entry(id).or_default().clone()
    }

    /// Scrolls block `ix` into view; this frame doesn't pull the view back
    /// to the foot (see [`Self::keep_at_foot`]).
    pub(crate) fn aim_at_block(&mut self, ix: usize) {
        self.scroll_aimed = true;
        self.scroll.scroll_to_item(ix + view::FIRST_BLOCK_ITEM);
    }

    /// Phase 18 QA D1, D2: a view that ended the last frame at the foot
    /// stays there while what is below grows, whenever it grows (a card,
    /// the aborted bar, a code run's output that lands a frame later). The
    /// test uses the last frame's position, before anything was appended,
    /// and the scroll itself happens in this frame's prepaint, after
    /// layout. A block scrolled to on purpose wins for its frame.
    pub(crate) fn keep_at_foot(&mut self, rem: Pixels) {
        if std::mem::take(&mut self.scroll_aimed) {
            return;
        }
        if follows(self.scroll.offset().y, self.scroll.max_offset().y, gpui_kit::rems(0.1333).to_pixels(rem)) {
            self.scroll.scroll_to_bottom();
        }
    }

    pub fn select_block(&mut self, ix: Option<usize>, cx: &mut Context<Self>) {
        self.selected = ix.filter(|i| *i < self.blocks.len());
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // ⌃R
    // -----------------------------------------------------------------------

    pub(super) fn on_search_history(&mut self, _: &crate::SearchHistory, window: &mut Window, cx: &mut Context<Self>) {
        self.open_search(window, cx);
    }

    pub fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((search, _)) = &self.search {
            search.update(cx, |s, cx| s.focus(window, cx));
            return;
        }
        let initial = self.input(cx);
        let connection = self.connection;
        let kinds = self.shows_run_kinds().then(|| (self.kinds_by_input(), self.agent_name().unwrap_or("Agent").to_string()));
        // This terminal's names first (they are the newest), History's under them.
        let names: HashMap<String, BlockName> = self.blocks.iter().filter_map(|b| Some((sql_key(b.statements.last()?), b.name.clone()?))).collect();
        let search = cx.new(|cx| HistorySearch::new(connection, initial.trim(), kinds, names, window, cx));
        let sub = cx.subscribe_in(&search, window, |this, _, e: &SearchEvent, window, cx| {
            this.search = None;
            match e {
                SearchEvent::Put(sql) => this.set_input(&names::strip_names(sql), window, cx),
                SearchEvent::Run(sql) => {
                    let sql = sql.clone();
                    this.focus_prompt(window, cx);
                    this.submit(&sql, window, cx);
                }
                SearchEvent::Close => {}
            }
            this.focus_prompt(window, cx);
            cx.notify();
        });
        search.update(cx, |s, cx| s.focus(window, cx));
        self.search = Some((search, sub));
        cx.notify();
    }

    pub fn search(&self) -> Option<&Entity<HistorySearch>> {
        self.search.as_ref().map(|(s, _)| s)
    }
}
