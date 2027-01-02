//! The async side of a terminal run: the queue of steps a block works
//! through and what each step (SQL, `\watch`, catalog commands, file
//! commands) does on the tab's own session.
//!
//! Not here: the tab's state and the methods these steps call back into
//! (`tab.rs`, `TerminalTab`), drawing (`view.rs`).

use super::*;
use jnana_db::Who;

/// Runs block `id`'s steps in order (`first`: a confirmed step, with its
/// token, before them), then finishes the block.
pub(super) async fn run_queue(
    this: &WeakEntity<TerminalTab>,
    id: u64,
    mut queue: VecDeque<Queued>,
    first: Option<(Queued, ConfirmToken)>,
    cx: &mut AsyncWindowContext,
) {
    let mut first = first;
    loop {
        let (q, token) = match first.take() {
            Some((q, token)) => (q, Some(token)),
            None => match queue.pop_front() {
                Some(q) => (q, None),
                None => break,
            },
        };
        let flow = run_step(this, id, q, token, cx).await;
        match flow {
            None => return,
            Some(Flow::Next(more)) => {
                for s in more.into_iter().rev() {
                    queue.push_front(s);
                }
            }
            Some(Flow::Stop) => {
                let mut not_run: Vec<String> = queue.iter().filter_map(|q| if let Step::Sql { text, .. } = &q.step { Some(text.clone()) } else { None }).collect();
                // A split input's later statements stop too.
                let dropped = this.update(cx, |t, _| t.drop_rest()).unwrap_or_default();
                let left = queue.len() + dropped.len();
                not_run.extend(dropped);
                let count = not_run.len();
                let confirming = this.update(cx, |t, _| t.note_left(id, left, not_run)).unwrap_or(false);
                // A question stops the input: nothing after it runs, also
                // after the answer (phase 14 rule).
                let line = if confirming && count > 0 {
                    Some(not_run_line(count))
                } else if !confirming && left > 0 {
                    let word = this.read_with(cx, |t, _| t.cut_word()).unwrap_or("Stopped");
                    Some(format!("{word}; the rest of the input was not run ({left} {}).", plural(left, "step", "steps")))
                } else {
                    None
                };
                if let Some(line) = line {
                    _ = this.update(cx, |t, cx| t.push_lines(id, vec![Line::muted(line)], Mark::Ok, cx));
                }
                break;
            }
            Some(Flow::NotSent) => {
                let mut unsent: Vec<String> = queue.iter().filter_map(|q| if let Step::Sql { text, .. } | Step::Watch { text, .. } = &q.step { Some(text.clone()) } else { None }).collect();
                unsent.extend(this.update(cx, |t, _| t.drop_rest()).unwrap_or_default());
                if !unsent.is_empty() {
                    let mut lines = vec![Line::muted("Not sent, as the CREATE above failed:")];
                    lines.extend(unsent.iter().map(|sql| Line::muted(format!("  {}", sql.lines().next().unwrap_or_default()))));
                    _ = this.update(cx, |t, cx| t.push_lines(id, lines, Mark::Ok, cx));
                }
                break;
            }
        }
        if this.read_with(cx, |t, _| t.running.as_ref().is_none_or(|r| r.cancelling)).unwrap_or(true) {
            // What a stop leaves unsent is said, not dropped.
            let unsent: Vec<String> = queue.iter().filter_map(|q| if let Step::Sql { text, .. } | Step::Watch { text, .. } = &q.step { Some(text.clone()) } else { None }).collect();
            _ = this.update(cx, |t, _| {
                if let Some(r) = t.running.as_mut() {
                    r.left.extend(unsent);
                }
            });
            break;
        }
    }
    _ = this.update_in(cx, |this, window, cx| this.finish(id, window, cx));
}

/// Waits for the terminal's session; `None` when the tab is gone, else the
/// session (or `None` in a simulated run) or why there is none.
/// A block's lines and mark when its session couldn't be had: "Not run ·
/// not connected: …" is not run (Refused), anything else an error.
fn attach_failed(m: String) -> (Vec<Line>, Mark) {
    if m.starts_with(offline::NOT_CONNECTED) {
        (vec![Line::new(LineKind::Refused, m)], Mark::Refused)
    } else {
        (vec![Line::new(LineKind::Error, m)], Mark::Error)
    }
}

/// `id`'s run waits for the connection here, and the time it spends doing
/// so is kept on that run (its time's tooltip names it), from the moment
/// this run first had to wait, never from an earlier statement's.
async fn attach(this: &WeakEntity<TerminalTab>, id: u64, cx: &mut AsyncWindowContext) -> Option<Result<Option<Arc<UserSession>>, String>> {
    let mut waiting_since: Option<Instant> = None;
    let outcome = loop {
        match this.update(cx, |t, cx| t.run_session(cx)).ok()? {
            Attach::Ready(s) => break Ok(Some(s)),
            Attach::Failed(m) => break Err(m),
            #[cfg(feature = "test-support")]
            Attach::Simulated => break Ok(None),
            Attach::Wait => {
                if this.read_with(cx, |t, _| t.running.as_ref().is_none_or(|r| r.cancelling)).unwrap_or(true) {
                    break Err("Cancelled before the terminal's connection opened.".into());
                }
                waiting_since.get_or_insert_with(Instant::now);
                cx.background_executor().timer(OPEN_POLL).await;
            }
        }
    };
    if let Some(since) = waiting_since {
        let spent = since.elapsed();
        _ = this.update(cx, |t, _| t.add_connecting(id, spent));
    }
    Some(outcome)
}

/// Runs a future on the database runtime from a window task; `None` when
/// the tab is already gone.
async fn on_db<F>(this: &WeakEntity<TerminalTab>, _cx: &mut AsyncWindowContext, fut: F) -> Option<F::Output>
where
    F: std::future::Future + Send + 'static,
    F::Output: Send + 'static,
{
    this.upgrade()?;
    // `on_tokio`'s future borrows the context it is given; a `'static` unit
    // keeps it free of the window's.
    Some(jnana_ui::on_tokio(&(), fut).await)
}

fn push(this: &WeakEntity<TerminalTab>, id: u64, lines: Vec<Line>, mark: Mark, cx: &mut AsyncWindowContext) -> Option<()> {
    this.update(cx, |t, cx| t.push_lines(id, lines, mark, cx)).ok()
}

/// One step of block `id` (`token`: an answered confirmation); `None` when
/// the tab is gone.
pub(super) async fn run_step(this: &WeakEntity<TerminalTab>, id: u64, q: Queued, token: Option<ConfirmToken>, cx: &mut AsyncWindowContext) -> Option<Flow> {
    let (cwd, name) = this.read_with(cx, |t, cx| (t.cwd.clone(), t.connection_name(cx))).ok()?;
    let base = q.file.as_deref().and_then(Path::parent).map(Path::to_path_buf);
    let resolve = |p: &Path| files::resolve(p, base.as_deref(), &cwd);
    match q.step.clone() {
        Step::Sql { text, expanded, output } => {
            return run_sql(this, id, &q, &text, expanded, output.map(|p| resolve(&p)), token, cx).await;
        }
        Step::Watch { text, every, expanded } => return run_watch(this, id, &q, &text, every, expanded, cx).await,
        Step::Output(text) => {
            if !text.is_empty() {
                push(this, id, text.lines().map(Line::out).collect(), Mark::Ok, cx)?;
            }
        }
        Step::Input(text) => {
            this.update(cx, |t, _| t.put_back = Some(text)).ok()?;
        }
        Step::Error(message) => {
            push(this, id, message.lines().map(|l| Line::new(LineKind::Error, l)).collect(), Mark::Error, cx)?;
        }
        Step::Quit => {
            this.update(cx, |_, cx| cx.emit(TerminalEvent::Quit)).ok()?;
            return Some(Flow::Stop);
        }
        Step::Meta(meta) => return run_meta(this, id, meta, cx).await,
        Step::Refused { why, instead, .. } => {
            let lines = this.read_with(cx, |t, cx| t.refusal_lines(&why, &instead, cx)).ok()?;
            push(this, id, lines, Mark::Refused, cx)?;
        }
        Step::Unsupported { command } => {
            let lines = vec![
                Line::new(LineKind::Refused, format!("{}.", console::unsupported_message(&command))),
                Line::muted(format!("Nothing was sent to {name}.")),
            ];
            push(this, id, lines, Mark::Refused, cx)?;
        }
        Step::Edit { text } => {
            this.update(cx, |t, cx| {
                let text = if text.trim().is_empty() {
                    t.console
                        .last_statement()
                        .map(str::to_string)
                        .or_else(|| t.blocks.iter().rev().find_map(|b| b.statements.last().cloned()))
                        .unwrap_or_default()
                } else {
                    text
                };
                cx.emit(TerminalEvent::EditInQueryTab { connection: t.connection, text });
                t.push_lines(id, vec![Line::muted(format!("Opened in a new {name} query tab."))], Mark::Ok, cx);
            })
            .ok()?;
        }
        Step::File(op) => return run_file(this, id, &q, op, &resolve, token, cx).await,
    }
    Some(Flow::Next(Vec::new()))
}

impl TerminalTab {
    /// Who the statements of block `id` are for, as its request says it. A
    /// guest's carry its note; in an agent's own terminal the session's tag
    /// names it.
    fn run_who(&self, id: u64) -> Who {
        let Some(block) = self.blocks.iter().find(|b| b.id == id) else { return Who::You };
        let guest = self.session().is_some_and(|s| s.agent().is_none());
        let note = || {
            let session = self.collab.sessions.get(&id);
            // In an agent's own terminal the session's tag names it, where
            // the app didn't say which session it is.
            let agent = block.agent.as_ref().filter(|_| guest || session.is_some())?;
            Some(jnana_db::AgentNote {
                name: agent.name.as_str().into(),
                reason: Some(agent.reason.as_str()).filter(|r| !r.is_empty()).map(Into::into),
                agent_name: agent.display.clone().or_else(|| self.guest_name(&agent.name)).map(Into::into),
                code: self.collab.code_step_ref.clone(),
                session: session.map(|s| s.token.as_str().into()),
                may_write: session.is_some_and(|s| s.may_write),
            })
        };
        match block.by() {
            // Also the COMMIT Jnana sends for it (`sent_by`, for the words
            // alone): what is sent for an agent passes the agent's doors.
            block::RunBy::Agent => Who::Agent(note()),
            block::RunBy::Jnana => Who::Jnana(None),
            // "Run it" on an agent's ask is the person's.
            block::RunBy::You | block::RunBy::Assisted => Who::You,
        }
    }
}

/// A statement through the gate on the terminal's session.
#[allow(clippy::too_many_arguments)]
async fn run_sql(
    this: &WeakEntity<TerminalTab>,
    id: u64,
    q: &Queued,
    text: &str,
    expanded: bool,
    output: Option<PathBuf>,
    token: Option<ConfirmToken>,
    cx: &mut AsyncWindowContext,
) -> Option<Flow> {
    if text.trim().is_empty() {
        return Some(Flow::Next(Vec::new()));
    }
    let session = match attach(this, id, cx).await? {
        Ok(s) => s,
        Err(m) => {
            {
                let (lines, mark) = attach_failed(m);
                push(this, id, lines, mark, cx)?;
            }
            return Some(Flow::Stop);
        }
    };
    // Decision 10: server-side files go through as SQL, with a warning on Production.
    // `typed`: what the user typed when the console wrapped it (bind
    // variables, EXEC), so the transaction and History list that.
    let (engine, production, title, row_limit, typed) = this
        .read_with(cx, |t, cx| {
            (t.engine, t.is_production(cx), t.title(), ConnectionRegistry::global(cx).read(cx).row_limit(cx), t.console.typed_for(text).map(str::to_string))
        })
        .ok()?;
    // For the second try past the gate's question.
    let (output_again, had_token) = (output.clone(), token.is_some());
    if production && let Some(w) = console::server_side_file(engine, text) {
        push(this, id, vec![Line::new(LineKind::Note, w)], Mark::Ok, cx)?;
    }
    let gated = match &session {
        Some(session) => {
            // An agent's run keeps its reason with the name in History.
            let reason = this
                .read_with(cx, |t, _| {
                    let b = t.blocks.iter().find(|b| b.id == id)?;
                    b.agent.as_ref().filter(|a| b.by() == block::RunBy::Agent && !a.reason.is_empty()).map(|a| a.reason.clone())
                })
                .ok()
                .flatten();
            let who = this.read_with(cx, |t, _| t.run_who(id)).ok()?;
            let mut request = record::named(record::request(who, &title, token, q.file.clone()), q.name.as_ref(), reason);
            request.needs_txn = this.update(cx, |t, _| t.running.as_mut().filter(|r| r.block == id).and_then(|r| r.needs_txn.take())).ok()?;
            let (handle, done) = session.start_console_typed(text, typed.as_deref(), row_limit, request);
            let sent = Instant::now();
            this.update(cx, |t, cx| {
                if let Some(r) = t.running.as_mut().filter(|r| r.block == id) {
                    r.handle = Some(handle);
                    r.sent.get_or_insert(sent);
                    r.past_limit = None;
                    cx.notify();
                }
            })
            .ok()?;
            let _past_limit = this.update(cx, |t, cx| t.watch_past_limit(id, session.clone(), cx)).ok()?;
            let clock = done.clock();
            let answer = done.await;
            let resumed = Instant::now();
            this.update(cx, |t, _| t.add_answered(id, sent.elapsed(), answer.as_ref().ok(), clock.marks(), resumed)).ok()?;
            match answer {
                Ok(g) => g,
                // Dropped before it finished: the tab closed, Stop, or its
                // connection closed under it (a reconnect), which is said.
                Err(_) => {
                    this.update(cx, |t, cx| {
                        if t.running.as_ref().is_some_and(|r| r.block == id && !r.cancelling) {
                            let line = Line::new(LineKind::Refused, "Not run: the connection was closed before the statement was sent.");
                            t.push_lines(id, vec![line], Mark::Refused, cx);
                        }
                    })
                    .ok()?;
                    return Some(Flow::Stop);
                }
            }
        }
        None => {
            // A headless run's statement is sent too.
            this.update(cx, |t, cx| {
                if let Some(r) = t.running.as_mut().filter(|r| r.block == id) {
                    r.sent.get_or_insert(Instant::now());
                    cx.notify();
                }
            })
            .ok()?;
            let answered = simulated(this, text, cx).await?;
            #[cfg(feature = "test-support")]
            while this.update(cx, |t, _| t.holds_answer_for_stop()).ok()? {
                cx.background_executor().timer(OPEN_POLL).await;
            }
            answered
        }
    };
    let in_txn = session.as_ref().is_some_and(|s| s.snapshot().txn.is_some());
    match gated {
        Gated::Ran(r) => {
            let (mut lines, mut mark, mut on_error) = this
                .update(cx, |t, cx| {
                    let began = Instant::now();
                    let taken = t.take_result(id, &r, expanded, in_txn, cx);
                    if let Some(run) = t.running.as_mut().filter(|run| run.block == id) {
                        run.taking += began.elapsed();
                    }
                    taken
                })
                .ok()?;
            // The server's time of the statement and its further parts.
            let mut timed: Vec<(String, Duration)> = vec![(r.sql.clone(), r.elapsed)];
            // What the console reads after the statement: DBMS_OUTPUT goes
            // above the result, mysql warnings below it.
            if let Some(session) = &session {
                let follow = this.read_with(cx, |t, _| t.console.follow_up(&r.sql)).ok()?;
                for meta in follow {
                    match meta {
                        Meta::ServerOutput => {
                            let s = session.clone();
                            // A second trip to the db thread and back, after
                            // the answer: timed, so its wait is named.
                            let trip = Instant::now();
                            let read = on_db(this, cx, async move { console::server_output(&s).await }).await?;
                            this.update(cx, |t, _| t.add_follow_up(id, trip.elapsed())).ok()?;
                            let shown = this.update(cx, |t, _| read.ok().and_then(|l| t.console.server_output(l))).ok()?;
                            if let Some(text) = shown {
                                let mut above: Vec<Line> = text.lines().map(|l| messages::server_line(engine, l)).collect();
                                above.append(&mut lines);
                                lines = above;
                            }
                        }
                        // mysql: a CALL's further result sets and closing
                        // OK, the rest of a delimited group (to its first
                        // error). Each is a result of its own after a blank
                        // line, with `\G` too; the worst mark wins and the
                        // first failing part decides what happens next.
                        Meta::MoreResults => {
                            let mut outcomes = Vec::new();
                            for part in session.take_more_results() {
                                timed.push((part.sql.clone(), part.elapsed));
                                let (part_lines, part_mark, part_on_error) =
                                    this.update(cx, |t, cx| t.take_result(id, &part, expanded, in_txn, cx)).ok()?;
                                if !lines.is_empty() {
                                    lines.push(Line::out(""));
                                }
                                lines.extend(part_lines);
                                outcomes.push((part_mark, part_on_error));
                            }
                            (mark, on_error) = fold_parts(mark, on_error, outcomes);
                        }
                        other => {
                            let (s, f) = (session.clone(), this.read_with(cx, |t, _| t.console.formatter()).ok()?);
                            let trip = Instant::now();
                            let described = on_db(this, cx, async move { console::describe(&s, &other, &f).await }).await?;
                            this.update(cx, |t, _| t.add_follow_up(id, trip.elapsed())).ok()?;
                            if let Ok(text) = described
                                && !text.is_empty()
                            {
                                lines.extend(text.lines().map(Line::out));
                            }
                        }
                    }
                }
                // An error past the rows kept is a further part on every
                // server (a CALL's parts were taken above).
                let mut outcomes = Vec::new();
                for part in session.take_more_results() {
                    let (part_lines, part_mark, part_on_error) =
                        this.update(cx, |t, cx| t.take_result(id, &part, expanded, in_txn, cx)).ok()?;
                    lines.extend(part_lines);
                    outcomes.push((part_mark, part_on_error));
                }
                (mark, on_error) = fold_parts(mark, on_error, outcomes);
            }
            let spent = server_time(timed.iter().map(|(sql, d)| (sql.as_str(), *d)));
            this.update(cx, |t, _| t.add_server_time(id, spent)).ok()?;
            // psql `\g file`: the result goes to the file instead.
            if let Some(path) = output.filter(|_| mark == Mark::Ok) {
                let text = lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n");
                lines = match files::write_text(&path, &format!("{text}\n")) {
                    Ok(()) => vec![Line::linked(LineKind::Muted, format!("Wrote the result to {}", path.display()), path)],
                    Err(e) => vec![Line::linked(LineKind::Error, format!("{}: {e}", path.display()), path)],
                };
            }
            push(this, id, lines, mark, cx)?;
            // What Jnana didn't send ends an agent's input: the rest was
            // written for a run that had it (a COMMIT after a BEGIN that
            // wasn't sent would save your work).
            if r.error_kind == Some(jnana_db::ErrorKind::Refused)
                && matches!(on_error, OnError::Continue)
                && this.read_with(cx, |t, _| matches!(t.run_who(id), Who::Agent(_))).ok()?
            {
                on_error = OnError::Stop { then: None };
            }
            // A program that wasn't created: nothing pasted with it is sent.
            let no_program = matches!(r.outcome, jnana_db::Outcome::Error(_) | jnana_db::Outcome::Unknown(_)) && console::creates_program(&r.sql);
            match on_error {
                OnError::Continue if no_program => Some(Flow::NotSent),
                OnError::Continue => Some(Flow::Next(Vec::new())),
                OnError::Stop { then } => {
                    if let (Some(end), Some(session)) = (then, &session) {
                        let sql = match end {
                            EndTxn::Commit => "COMMIT",
                            EndTxn::Rollback => "ROLLBACK",
                        };
                        // Sent for whoever's block this is.
                        let who = this.read_with(cx, |t, _| t.run_who(id)).ok()?;
                        let (handle, done) = session.start_console(sql, 0, record::request(who, &title, None, None));
                        let ended = done.await;
                        drop(handle);
                        match ended {
                            // An agent's, over something of yours: not sent,
                            // and never told as sent.
                            Ok(Gated::Ran(r)) if r.error_kind == Some(jnana_db::ErrorKind::Refused) => {
                                let why = match &r.outcome {
                                    jnana_db::Outcome::Error(e) if e != jnana_db::NEEDS_WORD => e.as_str(),
                                    _ => "it needs your word",
                                };
                                let line = Line::muted(format!("{sql} not sent: {why} (WHENEVER SQLERROR EXIT)"));
                                push(this, id, vec![line], Mark::Refused, cx)?;
                            }
                            Ok(Gated::Ran(r)) => {
                                this.update(cx, |t, _| t.add_server_time(id, r.elapsed)).ok()?;
                                let (mut lines, mark, _) = this.update(cx, |t, cx| t.take_result(id, &r, false, false, cx)).ok()?;
                                // Nobody typed it: said whose it is.
                                lines.insert(0, Line::muted(format!("{sql} sent by Jnana (WHENEVER SQLERROR EXIT)")));
                                push(this, id, lines, mark, cx)?;
                            }
                            Ok(Gated::Refused(r)) => {
                                let line = Line::muted(format!("{sql} not sent: {} (WHENEVER SQLERROR EXIT)", r.message));
                                push(this, id, vec![line], Mark::Refused, cx)?;
                            }
                            _ => {}
                        }
                    }
                    Some(Flow::Stop)
                }
            }
        }
        // An agent's statement is never asked Jnana's question (the user's
        // call, 16 Dec): its write card or Always allow writes decided. It
        // simply runs, with nothing extra (the user: "drop the note").
        Gated::NeedsConfirmation(c) if !had_token && this.read_with(cx, |t, _| t.skips_question(id)).ok()? => {
            Box::pin(run_sql(this, id, q, text, expanded, output_again, Some(c.token), cx)).await
        }
        Gated::NeedsConfirmation(c) => {
            let lines = this.update(cx, |t, cx| t.gate_lines(id, q, c, cx)).ok()?;
            push(this, id, lines, Mark::Refused, cx)?;
            Some(Flow::Stop)
        }
        Gated::Refused(r) => {
            if r.reason == jnana_db::RefuseReason::TxnGone {
                this.update(cx, |t, _| t.collab.txn_gone = Some(id)).ok()?;
            }
            let lines = this.read_with(cx, |t, cx| t.refusal_lines(&r.message, "", cx)).ok()?;
            push(this, id, lines, Mark::Refused, cx)?;
            Some(Flow::Stop)
        }
    }
}

/// psql `\watch`: the statement again every `every`, until Esc.
async fn run_watch(
    this: &WeakEntity<TerminalTab>,
    id: u64,
    q: &Queued,
    text: &str,
    every: Duration,
    expanded: bool,
    cx: &mut AsyncWindowContext,
) -> Option<Flow> {
    this.update(cx, |t, _| {
        if let Some(r) = t.running.as_mut().filter(|r| r.block == id) {
            r.watch = true;
        }
    })
    .ok()?;
    loop {
        let header = format!("{} (every {})", chrono::Local::now().format("%a %d %b %Y %H:%M:%S"), crate::prompt::duration(every));
        push(this, id, vec![Line::muted(header)], Mark::Ok, cx)?;
        if let Flow::Stop = run_sql(this, id, q, text, expanded, None, None, cx).await? {
            return Some(Flow::Stop);
        }
        push(this, id, vec![Line::out("")], Mark::Ok, cx)?;
        this.update(cx, |t, _| {
            if let Some(b) = t.block_mut(id) {
                b.keep_last_lines(crate::block::WATCH_LINES);
            }
        })
        .ok()?;
        cx.background_executor().timer(every).await;
        if this.read_with(cx, |t, _| t.running.as_ref().is_none_or(|r| r.cancelling || r.block != id)).unwrap_or(true) {
            return Some(Flow::Stop);
        }
    }
}

/// A catalog or session command, run with `describe`.
async fn run_meta(this: &WeakEntity<TerminalTab>, id: u64, meta: Meta, cx: &mut AsyncWindowContext) -> Option<Flow> {
    let session = match attach(this, id, cx).await? {
        Ok(Some(s)) => s,
        Ok(None) => {
            push(this, id, vec![Line::muted("(no server in this run)")], Mark::Ok, cx)?;
            return Some(Flow::Next(Vec::new()));
        }
        Err(m) => {
            {
                let (lines, mark) = attach_failed(m);
                push(this, id, lines, mark, cx)?;
            }
            return Some(Flow::Stop);
        }
    };
    let server_output = meta == Meta::ServerOutput;
    let text = if server_output {
        let s = session.clone();
        match on_db(this, cx, async move { console::server_output(&s).await }).await? {
            Ok(lines) => Ok(this.update(cx, |t, _| t.console.server_output(lines)).ok()?.unwrap_or_default()),
            Err(e) => Err(e),
        }
    } else {
        let f = this.read_with(cx, |t, _| t.console.formatter()).ok()?;
        on_db(this, cx, async move { console::describe(&session, &meta, &f).await }).await?
    };
    match text {
        Ok(text) if server_output => {
            let engine = this.read_with(cx, |t, _| t.engine).ok()?;
            push(this, id, text.lines().map(|l| messages::server_line(engine, l)).collect(), Mark::Ok, cx)?
        }
        Ok(text) => push(this, id, text.lines().map(Line::out).collect(), Mark::Ok, cx)?,
        Err(e) => push(this, id, format!("{e:#}").lines().map(|l| Line::new(LineKind::Error, l)).collect(), Mark::Error, cx)?,
    }
    Some(Flow::Next(Vec::new()))
}

/// A file command: the console parsed it, the terminal does the I/O.
async fn run_file(
    this: &WeakEntity<TerminalTab>,
    id: u64,
    q: &Queued,
    op: FileOp,
    resolve: &dyn Fn(&Path) -> PathBuf,
    token: Option<ConfirmToken>,
    cx: &mut AsyncWindowContext,
) -> Option<Flow> {
    let failed = |path: &Path, e: std::io::Error| vec![Line::linked(LineKind::Error, format!("{}: {e}", path.display()), path.to_path_buf())];
    match op {
        FileOp::Execute { path, relative } => {
            // Decision 11: relative paths resolve from the folder of the file
            // being run (`\ir`, `@@`, and `\i`, `@` inside a file alike).
            let _ = relative;
            let path = resolve(&path);
            if q.depth >= MAX_DEPTH {
                push(this, id, vec![Line::new(LineKind::Error, format!("{}: files nested more than {MAX_DEPTH} deep; stopped.", path.display()))], Mark::Error, cx)?;
                return Some(Flow::Stop);
            }
            match files::read_text(&path) {
                Err(e) => {
                    push(this, id, failed(&path, e), Mark::Error, cx)?;
                    return Some(Flow::Stop);
                }
                Ok(text) => {
                    let steps = this.update(cx, |t, _| t.console.parse_script(&text)).ok()?;
                    let n = steps.iter().filter(|s| matches!(s, Step::Sql { .. } | Step::Watch { .. })).count();
                    let header = format!("{} · {n} {}", path.display(), plural(n, "statement", "statements"));
                    push(this, id, vec![Line::linked(LineKind::Muted, header, path.clone())], Mark::Ok, cx)?;
                    let mut out = Vec::new();
                    let mut i = 0;
                    for s in steps {
                        if let Step::Sql { text, .. } = &s {
                            i += 1;
                            let first = text.lines().next().unwrap_or_default();
                            let line = format!("{i} of {n}   {first}");
                            out.push(Queued { step: Step::Output(String::new()), file: Some(path.clone()), depth: q.depth + 1, name: None });
                            out.push(Queued { step: Step::Output(line), file: Some(path.clone()), depth: q.depth + 1, name: None });
                        }
                        out.push(Queued { step: s, file: Some(path.clone()), depth: q.depth + 1, name: None });
                    }
                    return Some(Flow::Next(out));
                }
            }
        }
        FileOp::LoadStatement { path } => {
            let path = resolve(&path);
            match files::read_text(&path) {
                Err(e) => push(this, id, failed(&path, e), Mark::Error, cx)?,
                Ok(text) => {
                    this.update(cx, |t, _| t.put_back = Some(text.trim_end().to_string())).ok()?;
                    push(this, id, vec![Line::linked(LineKind::Muted, format!("Loaded {} into the prompt.", path.display()), path)], Mark::Ok, cx)?;
                }
            }
        }
        FileOp::WriteOutput { path: None, .. } => {
            let was = this.update(cx, |t, _| t.spool.take()).ok()?;
            let text = match was {
                Some(p) => vec![Line::linked(LineKind::Muted, format!("Output comes back here; {} is closed.", p.display()), p)],
                None => vec![Line::muted("Output already comes here.")],
            };
            push(this, id, text, Mark::Ok, cx)?;
        }
        FileOp::WriteOutput { path: Some(path), append } => {
            let path = resolve(&path);
            match files::start_output(&path, append) {
                Err(e) => push(this, id, failed(&path, e), Mark::Error, cx)?,
                Ok(()) => {
                    this.update(cx, |t, _| t.spool = Some(path.clone())).ok()?;
                    let verb = if append { "Output is added to" } else { "Output goes to" };
                    push(
                        this,
                        id,
                        vec![
                            Line::linked(LineKind::Out, format!("{verb} {}", path.display()), path),
                            Line::muted("Results are also written there until the output file is closed."),
                        ],
                        Mark::Ok,
                        cx,
                    )?;
                }
            }
        }
        FileOp::WriteStatement { path, text, append } => {
            let path = resolve(&path);
            let body = if text.ends_with('\n') { text } else { format!("{text}\n") };
            let written = if append { files::append_text(&path, &body) } else { files::write_text(&path, &body) };
            match written {
                Err(e) => push(this, id, failed(&path, e), Mark::Error, cx)?,
                Ok(()) => push(this, id, vec![Line::linked(LineKind::Out, format!("Wrote the statement to {}", path.display()), path)], Mark::Ok, cx)?,
            }
        }
        FileOp::WriteData { query, path, format } => {
            let session = match attach(this, id, cx).await? {
                Ok(Some(s)) => s,
                Ok(None) => return Some(Flow::Next(Vec::new())),
                Err(m) => {
                    {
                let (lines, mark) = attach_failed(m);
                push(this, id, lines, mark, cx)?;
            }
                    return Some(Flow::Stop);
                }
            };
            let title = this.read_with(cx, |t, _| t.title()).ok()?;
            let who = this.read_with(cx, |t, _| t.run_who(id)).ok()?;
            let req = record::request(who, &title, token, q.file.clone());
            let path = path.map(|p| resolve(&p));
            let part = path.as_deref().map(files::PartFile::new);
            // The rows go to the file as they come, so none is left out for
            // being one of many.
            let (copied, part) = on_db(this, cx, async move {
                let copied = console::copy_out(&session, &query, &format, req, || match &part {
                    Some(part) => part.open().map(files::CopyTo::File),
                    None => Ok(files::CopyTo::Block(Vec::new())),
                })
                .await;
                (copied, part)
            })
            .await?;
            match copied {
                Err(e) => match (e.downcast::<std::io::Error>(), &path) {
                    // The file couldn't be written.
                    (Ok(e), Some(path)) => {
                        push(this, id, failed(path, e), Mark::Error, cx)?;
                        return Some(Flow::Stop);
                    }
                    (Ok(e), None) => push(this, id, vec![Line::new(LineKind::Error, e.to_string())], Mark::Error, cx)?,
                    (Err(e), _) => push(this, id, format!("{e:#}").lines().map(|l| Line::new(LineKind::Error, l)).collect(), Mark::Error, cx)?,
                },
                Ok(Gated::Ran((c, out))) => {
                    let summary = this.read_with(cx, |t, _| t.console.copied(c.rows, c.elapsed)).ok()?;
                    let mut lines: Vec<Line> = Vec::new();
                    match out {
                        // `to stdout`: the data in the block.
                        files::CopyTo::Block(text) => lines.extend(String::from_utf8_lossy(&text).lines().map(Line::out)),
                        files::CopyTo::File(file) => {
                            drop(file);
                            let (Some(path), Some(part)) = (path, part) else { return Some(Flow::Stop) };
                            if let Err(e) = part.keep() {
                                push(this, id, failed(&path, e), Mark::Error, cx)?;
                                return Some(Flow::Stop);
                            }
                            lines.push(Line::linked(
                                LineKind::Muted,
                                format!("Wrote {} {} to {}", c.rows, plural(c.rows as usize, "row", "rows"), path.display()),
                                path,
                            ));
                        }
                    }
                    lines.extend(summary.lines().map(Line::out));
                    // Said under the count, to the person and to an agent alike.
                    if !c.rounded.is_empty() {
                        lines.push(Line::new(LineKind::Note, format!("{}: {}", jnana_db::FLOAT_ROUNDED, c.rounded.join(", "))));
                    }
                    push(this, id, lines, Mark::Ok, cx)?;
                }
                Ok(Gated::NeedsConfirmation(c)) => {
                    let lines = this.update(cx, |t, cx| t.gate_lines(id, q, c, cx)).ok()?;
                    push(this, id, lines, Mark::Refused, cx)?;
                    return Some(Flow::Stop);
                }
                Ok(Gated::Refused(r)) => {
                    let lines = this.read_with(cx, |t, cx| t.refusal_lines(&r.message, "", cx)).ok()?;
                    push(this, id, lines, Mark::Refused, cx)?;
                    return Some(Flow::Stop);
                }
            }
        }
        FileOp::ReadData { path, table, columns, format } => {
            let path = resolve(&path);
            let data = match files::read_text(&path) {
                Ok(d) => d,
                Err(e) => {
                    push(this, id, failed(&path, e), Mark::Error, cx)?;
                    return Some(Flow::Stop);
                }
            };
            let session = match attach(this, id, cx).await? {
                Ok(Some(s)) => s,
                Ok(None) => return Some(Flow::Next(Vec::new())),
                Err(m) => {
                    {
                let (lines, mark) = attach_failed(m);
                push(this, id, lines, mark, cx)?;
            }
                    return Some(Flow::Stop);
                }
            };
            push(this, id, vec![Line::linked(LineKind::Muted, format!("Reading {}", path.display()), path.clone())], Mark::Ok, cx)?;
            let title = this.read_with(cx, |t, _| t.title()).ok()?;
            // Through the Production gate like any typed write.
            let who = this.read_with(cx, |t, _| t.run_who(id)).ok()?;
            let req = record::request(who, &title, token, q.file.clone());
            let started = Instant::now();
            let loaded = on_db(this, cx, async move { console::copy_in(&session, &table, &columns, &format, &data, req).await }).await?;
            match loaded {
                Err(e) => push(this, id, format!("{e:#}").lines().map(|l| Line::new(LineKind::Error, l)).collect(), Mark::Error, cx)?,
                Ok(Gated::Ran(n)) => {
                    let summary = this.read_with(cx, |t, _| t.console.copied(n, started.elapsed())).ok()?;
                    push(this, id, summary.lines().map(Line::out).collect(), Mark::Ok, cx)?;
                }
                Ok(Gated::NeedsConfirmation(c)) => {
                    let lines = this.update(cx, |t, cx| t.gate_lines(id, q, c, cx)).ok()?;
                    push(this, id, lines, Mark::Refused, cx)?;
                    return Some(Flow::Stop);
                }
                Ok(Gated::Refused(r)) => {
                    let lines = this.read_with(cx, |t, cx| t.refusal_lines(&r.message, "", cx)).ok()?;
                    push(this, id, lines, Mark::Refused, cx)?;
                    return Some(Flow::Stop);
                }
            }
        }
    }
    Some(Flow::Next(Vec::new()))
}

/// A simulated run's answer (headless tests); never without the feature.
#[cfg(feature = "test-support")]
async fn simulated(this: &WeakEntity<TerminalTab>, text: &str, cx: &mut AsyncWindowContext) -> Option<Gated<StatementResult>> {
    let answer = this.read_with(cx, |t, _| t.simulated.clone()).ok()??;
    match answer(text) {
        Some(g) => Some(g),
        None => std::future::pending().await,
    }
}

#[cfg(not(feature = "test-support"))]
async fn simulated(_: &WeakEntity<TerminalTab>, _: &str, _: &mut AsyncWindowContext) -> Option<Gated<StatementResult>> {
    None
}
