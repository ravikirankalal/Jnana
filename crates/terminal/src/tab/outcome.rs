//! What a run leaves in its block: result lines taken from a statement,
//! refusal and gate lines, a block's end (marks, times, the spool file) and
//! the debounced save of the transcript.
//!
//! Not here: starting or cancelling a run (`launch.rs`), the async steps
//! (`run.rs`), the confirmation card's answers (`tab.rs`), the per-block
//! transaction state (`block/transaction.rs`) and the saved-file format
//! (`store.rs`).

use super::*;

impl TerminalTab {
    pub(super) fn push_lines(&mut self, id: u64, lines: Vec<Line>, outcome: Mark, cx: &mut Context<Self>) {
        if let Some(r) = self.running.as_mut().filter(|r| r.block == id) {
            r.outcome = worse(r.outcome, outcome);
        }
        if let Some(b) = self.block_mut(id) {
            b.lines.extend(lines);
        }
        self.follow(cx);
        cx.notify();
    }

    /// Looks now and then whether the running statement's time limit passed
    /// with the statement left running (`jnana_db` decides that), and says so
    /// in its block. The watch ends with the returned task.
    pub(super) fn watch_past_limit(&self, id: u64, session: Arc<UserSession>, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(500)).await;
                let words = session.waiting_words();
                if this.update(cx, |t, cx| t.say_past_limit(id, words, cx)).is_err() {
                    break;
                }
            }
        })
    }

    /// `words`: what the session says of the run waiting or running on, or
    /// nothing any more. New words get a line in the block.
    pub(super) fn say_past_limit(&mut self, id: u64, words: Option<Arc<str>>, cx: &mut Context<Self>) {
        let Some(running) = self.running.as_mut().filter(|r| r.block == id && r.past_limit != words) else { return };
        running.past_limit = words.clone();
        let Some(words) = words else { return };
        // A block has no button: Esc leads to the warning, as ever.
        self.push_lines(id, vec![Line::new(LineKind::Note, format!("{words} Press Esc to stop it."))], Mark::Ok, cx);
    }

    /// What the run going is said to have been: "Cancelled" when the user
    /// cancelled their own statement, "Stopped" for everything else (an agent
    /// stopped, or its statement was).
    pub(super) fn cut_word(&self) -> &'static str {
        let own = self.running.as_ref().is_some_and(|r| r.by_user && self.blocks.iter().any(|b| b.id == r.block && b.run_by != block::RunBy::Agent));
        if own { "Cancelled" } else { "Stopped" }
    }

    pub(super) fn finish(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let word = self.cut_word();
        let Some(running) = self.running.take_if(|r| r.block == id) else { return };
        let stopped = running.cancelling;
        // A stop that came too late: what was sent answered, so the block
        // says what the server did, never "Cancelled." of a statement that
        // ran.
        let ran = running.sent.is_some() && running.outcome == Mark::Ok && !running.watch;
        // Nor of one whose outcome nobody knows.
        let mark = if stopped && !ran && !running.unknown {
            Mark::Cancelled
        } else if self.confirm.as_ref().is_some_and(|c| c.block == id) {
            Mark::Refused
        } else {
            running.outcome
        };
        // Run 8: what the user waited, the server's time kept beside it.
        self.stamp_times(&running);
        if stopped {
            let left = running.left.len();
            if left > 0 && mark != Mark::Cancelled {
                let line = format!("{word}; the rest of the input was not run ({left} {}).", plural(left, "step", "steps"));
                self.push_lines(id, vec![Line::muted(line)], Mark::Ok, cx);
            }
            self.collab.stopped_left = Some((id, running.left.clone()));
            self.collab.unknown_block = running.unknown.then_some(id);
        }
        self.end_block(id, mark, cx);
        // An agent's statement that ended the user's transaction unasked or
        // unseen: said at once.
        if let Some(ended) = self.session().and_then(|s| s.take_agent_ended()) {
            self.tell_agent_ended(ended, cx);
        }
        // Canvas P12–P14: your one-write transaction's end joins its block.
        let by_bar = self.end_by_bar.take();
        if mark == Mark::Ok {
            self.join_txn_end(id, by_bar, cx);
        }
        // The gate sits under the block that opened the transaction.
        match self.txn(cx) {
            // (The block's own id, unless it just joined another.)
            Some(_) if self.txn_block.is_none() => self.txn_block = Some(if self.blocks.iter().any(|b| b.id == id) { id } else { self.blocks.last().map_or(id, |b| b.id) }),
            Some(_) => {}
            None => self.txn_block = None,
        }
        if let Some(text) = self.put_back.take() {
            self.set_input(&text, window, cx);
        }
        // A block stopped at Jnana's question stops the input: the split
        // input's later statements never run (they're kept as not run).
        if let Some(c) = self.confirm.as_mut().filter(|c| c.block == id)
            && !self.rest.is_empty()
        {
            c.not_run.extend(self.rest.drain(..).map(|p| p.input));
        }
        // The next statement of a split input (not after Esc or a stop:
        // those cleared it).
        if !stopped
            && mark != Mark::Cancelled
            && let Some(next) = self.rest.pop_front()
        {
            self.launch_pending(next, window, cx);
            return;
        }
        // The sheet's next command (Reset runs one block per command).
        if let Some(command) = self.settings_queue.pop_front() {
            self.launch_as(command, true, window, cx);
            return;
        }
        // An automatic COMMIT ended (its line goes up), or one waited for
        // this run (e.g. a statement the user said Run anyway to).
        let waited = self.auto_commit.is_some();
        if waited {
            // After a stop nothing more is sent, a waiting COMMIT included.
            self.auto_commit_after(id, mark == Mark::Ok && !stopped, window, cx);
        }
        // 13 Dec: "Always allow my commits" is gone from the terminal; the
        // prompt's Autocommit checkbox (Confirm commits off) is the switch.
        if self.focus.contains_focused(window, cx) {
            self.focus_prompt(window, cx);
        }
    }

    /// Adds one statement's send-to-answer time, and the rows it returned,
    /// to block `id`'s run.
    ///
    /// `marks` are the run's own timestamps from db, `resumed` when this
    /// UI thread took the answer up: the answer's time is split by them.
    pub(super) fn add_answered(&mut self, id: u64, spent: Duration, answer: Option<&Gated<StatementResult>>, marks: jnana_db::RunMarks, resumed: Instant) {
        if let Some(r) = self.running.as_mut().filter(|r| r.block == id) {
            r.answered += spent;
            r.resumed = Some(resumed);
            let between = |a: Option<Instant>, b: Option<Instant>| match (a, b) {
                (Some(a), Some(b)) => b.saturating_duration_since(a),
                _ => Duration::ZERO,
            };
            let statement = match answer {
                Some(Gated::Ran(s)) => s.elapsed,
                _ => Duration::ZERO,
            };
            r.phases.lock_wait += between(marks.queued, marks.locked);
            r.phases.db_extra += between(marks.locked, marks.worked).saturating_sub(statement);
            r.phases.settling += between(marks.worked, marks.replied);
            r.phases.window_wait += between(marks.replied, Some(resumed));
            if let Some(Gated::Ran(StatementResult { outcome: jnana_db::Outcome::Rows(rows), .. })) = answer {
                r.rows += rows.row_count();
            }
        }
    }

    /// Run 8: the time a run's block shows is what the user waited, from
    /// ↵ (an agent's: from when it was sent) to its last line on screen;
    /// the server's own time stays as data (`Block::server`) and, with
    /// where the rest went, in the time's tooltip.
    pub(super) fn stamp_times(&mut self, running: &Running) {
        let held = running.held.as_ref().map(|(d, _)| *d);
        let waited = running.started.elapsed() + held.unwrap_or_default();
        // Before the send: the wait for the connection is named as that,
        // and only the rest (Jnana's own time to hand it over) is "before
        // it was sent". Both are measured from this run's own start.
        let to_send = running.sent.map(|s| s.saturating_duration_since(running.started)).unwrap_or_default();
        let timing = block::RunTiming {
            phases: running.phases,
            server: running.server,
            before_send: to_send.saturating_sub(running.connecting),
            connecting: running.connecting.min(to_send),
            answered: running.answered,
            rows: running.rows,
            held: running.held.as_ref().map(|(d, why)| (*d, why.to_string())),
        };
        self.log_slow_block(running, &timing, waited);
        if let Some(b) = self.block_mut(running.block) {
            b.elapsed = waited;
            b.server = running.server;
            b.held = held;
            b.took = timing.words(waited);
        }
    }

    /// `JNANA_TIMING`: one line for a block whose wait was more than 50 ms
    /// over its server time, naming each phase from ↵ to now (the block
    /// ends right after this), so the slow one names itself. Plain `Instant`
    /// reads; nothing at all when the variable is not set.
    fn log_slow_block(&self, running: &Running, timing: &block::RunTiming, waited: Duration) {
        if !super::view::timing_on() {
            return;
        }
        let ms = |d: Duration| d.as_secs_f64() * 1000.0;
        let server = running.server.unwrap_or_default();
        let overhead = waited.saturating_sub(server);
        let after = running.resumed.map(|t| t.elapsed()).unwrap_or_default();
        let p = running.phases;
        if overhead < Duration::from_millis(50) {
            self.finished_at.set(Some((running.block, Instant::now())));
            return;
        }
        let unmeasured = running.answered.saturating_sub(server).saturating_sub(p.total());
        let frame = self.frame_began.get().map(|t| t.elapsed()).unwrap_or_default();
        log::warn!(
            "terminal slow block #{}: overhead {:.0} ms of {:.0} ms (server {:.0}) = before_send {:.0} + connecting {:.0} + lock_wait {:.0} + db_layer {:.0} + settling {:.0} + window_wait {:.0} + unmeasured {:.0} + after_answer {:.0} (of which taking the result {:.0}, the notices trip to the db thread {:.0}); last frame began {:.0} ms ago; rows {}",
            running.block,
            ms(overhead),
            ms(waited),
            ms(server),
            ms(timing.before_send),
            ms(timing.connecting),
            ms(p.lock_wait),
            ms(p.db_extra),
            ms(p.settling),
            ms(p.window_wait),
            ms(unmeasured),
            ms(after),
            ms(running.taking),
            ms(p.follow_up),
            ms(frame),
            running.rows,
        );
        self.finished_at.set(Some((running.block, Instant::now())));
    }

    /// Adds the time block `id`'s run spent reading what its statement left
    /// (notices, warnings, DBMS_OUTPUT) after the answer.
    pub(super) fn add_follow_up(&mut self, id: u64, spent: Duration) {
        if let Some(r) = self.running.as_mut().filter(|r| r.block == id) {
            r.phases.follow_up += spent;
        }
    }

    /// Adds the time block `id`'s run waited for the connection to open.
    pub(super) fn add_connecting(&mut self, id: u64, spent: Duration) {
        if let Some(r) = self.running.as_mut().filter(|r| r.block == id) {
            r.connecting += spent;
        }
    }

    /// Adds a statement's server time to block `id`'s run.
    pub(super) fn add_server_time(&mut self, id: u64, spent: Duration) {
        if let Some(r) = self.running.as_mut().filter(|r| r.block == id) {
            r.server = Some(r.server.unwrap_or_default() + spent);
        }
    }

    pub(super) fn end_block(&mut self, id: u64, mark: Mark, cx: &mut Context<Self>) {
        let spool = self.spool.clone();
        let echoes = self.console.spool_echoes();
        let by_code_run = self.collab.code_run_stopped.take_if(|b| *b == id).is_some();
        let worded = self.collab.worded_cancel.take_if(|b| *b == id).is_some();
        let Some(b) = self.block_mut(id) else { return };
        b.mark = mark;
        // Where the statement's own lines said it, only a code run adds.
        if mark == Mark::Cancelled && (by_code_run || !worded) {
            b.lines.push(Line::muted(if by_code_run { code_run::STOPPED_LINE } else { "Cancelled." }));
        }
        let now = chrono::Local::now();
        b.finished = Some(now);
        // The output file gets what the block shows: mysql's tee and
        // SQL*Plus's SPOOL put the prompt and input first; psql's `\o`
        // writes the output alone (nothing when there is none). `\o`
        // itself isn't written.
        let (elapsed, text) = (b.elapsed, spool_text(&b.prompt, &b.input, &b.output_text(), echoes));
        let writes_spool = text.is_some() && !b.files().iter().any(|f| Some(f) == spool.as_ref());
        let text = text.unwrap_or_default();
        if let Some(path) = spool.filter(|_| writes_spool)
            && let Err(e) = files::append_output(&path, &text)
        {
            self.push_lines(id, vec![Line::new(LineKind::Error, format!("Couldn’t write to {}: {}", path.display(), jnana_ui::io_words(&e)))], Mark::Ok, cx);
        }
        self.last_run = Some((mark, elapsed, now));
        // Once, at the end: its end state and its time (ER5).
        let end = match mark {
            Mark::Ok => self.block_index(id).and_then(|ix| self.block_txn(ix, &self.blocks[ix], cx).0).map_or("Done", |s| s.words()),
            Mark::Error => "Failed",
            Mark::Cancelled => "Cancelled",
            Mark::Refused => "Refused",
            Mark::Running => "Running",
        };
        self.announced.push(format!("{end} · {}", prompt::duration(elapsed)));
        self.save(cx);
        cx.emit(TerminalEvent::RunningChanged);
        cx.emit(TerminalEvent::StateChanged);
        cx.notify();
    }

    /// Saves the terminal (Run 8: debounced and off the UI thread). Saves
    /// within `SAVE_AFTER` of the first become one write, taken when it
    /// is due; close and quit write at once ([`Self::write_saved`]).
    pub(super) fn save(&mut self, cx: &mut Context<Self>) {
        if self.save_due.is_some() {
            return;
        }
        self.save_due = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_AFTER).await;
            _ = this.update(cx, |t, cx| t.write_saved(false, cx));
        }));
    }

    /// Writes the saved terminal now: copied here, then written in the
    /// background (`wait` false), or before returning (close, quit). A
    /// pending debounced save is folded in.
    pub fn write_saved(&mut self, wait: bool, cx: &mut Context<Self>) {
        self.save_due = None;
        // An agent's terminal comes back with its connection too (14l).
        let ticket = self.writer.ticket();
        let (path, mut saved) = store::snapshot(self.id, &self.blocks, &self.recall, Some(&self.cwd), Some(self.console.snapshot()), store::Display { colour_results: self.colour_results }, cx);
        saved.input = store::kept_input(&self.editor.read(cx).value());
        saved.name = self.given.clone();
        let writer = self.writer.clone();
        if wait {
            writer.write(ticket, &path, &saved);
        } else {
            cx.background_spawn(async move {
                writer.write(ticket, &path, &saved);
            })
            .detach();
        }
    }

    /// [`Self::write_saved`] before returning, saying whether it failed: a
    /// connection is not closed over a terminal that couldn't be kept.
    pub fn keep_saved(&mut self, cx: &mut Context<Self>) -> std::io::Result<()> {
        self.save_due = None;
        let ticket = self.writer.ticket();
        let (path, mut saved) = store::snapshot(self.id, &self.blocks, &self.recall, Some(&self.cwd), Some(self.console.snapshot()), store::Display { colour_results: self.colour_results }, cx);
        saved.input = store::kept_input(&self.editor.read(cx).value());
        saved.name = self.given.clone();
        self.writer.try_write(ticket, &path, &saved)
    }

    /// Forgets the saved blocks (the tab was closed, not the app): a save
    /// still due, or being written, never brings the file back.
    pub fn forget(&mut self, cx: &mut Context<Self>) {
        self.save_due = None;
        self.writer.forget(&store::file(self.id, cx));
    }

    pub fn last_run(&self) -> Option<(Mark, Duration, chrono::DateTime<chrono::Local>)> {
        self.last_run
    }

    /// What the engine's client prints for `sql` ending well with no rows
    /// ("ROLLBACK" in psql, "Rollback complete." in SQL*Plus): the lines of
    /// a statement Jnana sent outside a block (QA Run 3, B9: its automatic
    /// rollback).
    pub(super) fn client_lines_for(&self, sql: &str) -> Vec<Line> {
        let r = StatementResult {
            sql: sql.to_string(),
            outcome: Outcome::Affected(0),
            elapsed: std::time::Duration::ZERO,
            error_kind: None,
            note: None,
            kind: jnana_db::StatementKind::Write,
            warnings: 0,
            sent: None,
        };
        let mut prev = None;
        self.console
            .format_lines(&r, false)
            .into_iter()
            .map(|l| {
                let role = l.role;
                let line = messages::result_line(l, false, prev);
                prev = Some(role);
                line
            })
            .collect()
    }

    /// Writes a statement's result into block `id`, with what follows it
    /// (DBMS_OUTPUT before, mysql warnings after); the table, the mark and
    /// what to do next.
    pub(super) fn take_result(&mut self, id: u64, r: &StatementResult, expanded: bool, in_txn: bool, cx: &mut Context<Self>) -> (Vec<Line>, Mark, OnError) {
        let failed = matches!(r.outcome, Outcome::Error(_) | Outcome::Unknown(_));
        if let Some(run) = self.running.as_mut().filter(|run| run.block == id) {
            run.unknown |= matches!(r.outcome, Outcome::Unknown(_));
        }
        if r.error_kind == Some(jnana_db::ErrorKind::Cancelled) {
            self.collab.worded_cancel = Some(id);
        }
        let on_error = self.console.observe(r, in_txn);
        let formatted = self.console.format_lines(r, expanded);
        // "Ran as: …" (Oracle's LIMIT rewrite) says what was sent, so it
        // comes first, muted italic; the other notes follow the result, one
        // line each, labelled.
        let notes: Vec<&str> = r.note.as_deref().map(|n| n.lines().collect()).unwrap_or_default();
        let (ran_as, notes): (Vec<&str>, Vec<&str>) = notes.into_iter().partition(|n| n.starts_with("Ran as"));
        let mut lines: Vec<Line> = ran_as.into_iter().map(|n| Line::new(LineKind::Muted, n).with_look(Look::RanAs)).collect();
        let empty = formatted.iter().all(|l| l.text.is_empty());
        if !empty {
            let first = lines.len();
            lines.extend(block_lines(formatted, failed));
            // A value too long to draw: the client prints the result once
            // more with it cut, for the block to draw in place of these.
            if let Some((short, first_cut)) = self.console.format_drawn(r, expanded) {
                let whole = lines.len() - first;
                if let Some(line) = lines.get_mut(first) {
                    line.drawn = Some(Box::new(block::Drawn { whole, lines: block_lines(short, failed), first_cut }));
                }
            }
            if failed {
                messages::mark_error(&mut lines);
                // MariaDB / MySQL print no statement or caret: drawn here
                // from "near '…'", not written to files.
                if self.engine == Engine::MySql
                    && let Some(message) = lines.iter().find(|l| l.text.contains(" near '")).map(|l| l.text.clone())
                {
                    lines.extend(messages::near_lines(&message, &r.sql));
                }
            }
        }
        lines.extend(notes.into_iter().map(messages::note_line));
        let engine = self.engine;
        if let Some(b) = self.block_mut(id) {
            b.statements.push(r.sql.clone());
            b.record_sent(r);
            if failed {
                b.record_error(r, engine);
            }
            if let Outcome::Rows(rows) = &r.outcome {
                b.table = Some(Table { engine: Some(engine), ..Table::from_result(rows) });
            }
            if let Some(n) = crate::block::rows_changed_by(&r.outcome, &r.sql, engine) {
                b.affected.push(crate::block::Affected { statement: r.sql.clone(), rows: n });
            }
        }
        let _ = cx;
        (lines, if failed { Mark::Error } else { Mark::Ok }, on_error)
    }

    /// Refused: "Not run: {why}", then the alternative, else that nothing
    /// was sent.
    pub(super) fn refusal_lines(&self, why: &str, instead: &str, cx: &App) -> Vec<Line> {
        let mut out = vec![Line::new(LineKind::Refused, format!("Not run: {why}"))];
        out.push(if instead.is_empty() {
            Line::muted(format!("Nothing was sent to {}.", self.connection_name(cx)))
        } else {
            Line::muted(instead.to_string())
        });
        out
    }

    pub(super) fn gate_lines(&mut self, id: u64, queued: &Queued, c: jnana_db::Confirmation, cx: &mut Context<Self>) -> Vec<Line> {
        let name = self.connection_name(cx);
        let engine = self.engine;
        let open = match self.txn_shown(cx) {
            TxnShown::Open { writes, uncounted } => Some((writes, uncounted)),
            TxnShown::Idle | TxnShown::Failed => None,
        };
        let truncates = c.reasons.iter().any(|r| matches!(r, jnana_db::Reason::UnboundedWrite { verb, .. } if is_truncate(verb)));
        let mut lines: Vec<Line> = c
            .reasons
            .iter()
            // TRUNCATE's own line already says whether it can be rolled back.
            // (With a transaction open, the question about committing it
            // stays.)
            .filter(|r| !(truncates && open.is_none() && matches!(r, jnana_db::Reason::ImplicitCommit { verb, .. } if is_truncate(verb))))
            .map(|r| {
                Line::new(
                    LineKind::Note,
                    match r {
                        jnana_db::Reason::UnboundedWrite { verb, table } => unbounded_text(verb, table.as_deref(), engine),
                        jnana_db::Reason::ImplicitCommit { verb, .. } => implicit_commit_text(verb, engine, &name, open),
                        jnana_db::Reason::AnalyzeRuns { verb } => format!("EXPLAIN ANALYZE runs the {verb}."),
                    },
                )
            })
            .collect();
        lines.push(Line::muted(RUN_ANYWAY_HINT));
        self.confirm = Some(PendingConfirm { block: id, queued: queued.clone(), token: c.token, left: 0, not_run: Vec::new() });
        self.last_confirm = None;
        lines
    }
}

/// What the client printed for a statement, as a block's lines: substitution's
/// "Ran as: …" (`:var`, `&var`) muted italic, as the LIMIT note is; the result
/// follows, each part as the console says it is. None for an empty print.
fn block_lines(formatted: Vec<jnana_db::console::FormattedLine>, failed: bool) -> Vec<Line> {
    if formatted.iter().all(|l| l.text.is_empty()) {
        return Vec::new();
    }
    let texts: Vec<&str> = formatted.iter().map(|l| l.text.as_str()).collect();
    let shown = ran_as_lines(&texts);
    let mut prev = None;
    formatted
        .into_iter()
        .enumerate()
        .map(|(i, l)| {
            let role = l.role;
            let line = if i < shown { Line::new(LineKind::Muted, l.text).with_look(Look::RanAs) } else { messages::result_line(l, failed, prev) };
            prev = Some(role);
            line
        })
        .collect()
}
