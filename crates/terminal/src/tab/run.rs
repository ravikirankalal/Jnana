//! The async side of a terminal run: the queue of steps a block works
//! through and what each step (SQL, `\watch`, catalog commands, file
//! commands) does on the tab's own session.
//!
//! Not here: the tab's state and the methods these steps call back into
//! (`tab.rs`, `TerminalTab`), the dry-run undo bookkeeping (`dry_undo.rs`),
//! drawing (`view.rs`).

use super::*;

/// Runs block `id`'s steps in order (`first`: a confirmed step, with its
/// token, before them), then finishes the block. A dry run's undo is sent
/// however it stops (an error under ON_ERROR_STOP or WHENEVER SQLERROR, a
/// refusal, Esc, a question), while a transaction is open: a dry run never
/// keeps a change or its own transaction, and never waits on a question.
pub(super) async fn run_queue(
    this: &WeakEntity<TerminalTab>,
    id: u64,
    mut queue: VecDeque<Queued>,
    mut guard: dry_undo::DryRunGuard,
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
        let sql = match &q.step {
            Step::Sql { text, .. } => Some(text.clone()),
            _ => None,
        };
        let flow = run_step(this, id, q, token, cx).await;
        if let Some(sql) = &sql {
            let ok = flow.as_ref().is_some_and(|f| matches!(f, Flow::Next(_)))
                && this.read_with(cx, |t, _| t.running.as_ref().is_none_or(|r| r.outcome == Mark::Ok)).unwrap_or(false);
            guard.ran(sql, ok);
        }
        match flow {
            None => return,
            Some(Flow::Next(more)) => {
                for s in more.into_iter().rev() {
                    queue.push_front(s);
                }
            }
            Some(Flow::Stop) => {
                // The dry run's undo, which is sent below, doesn't count as
                // not run.
                let mine: Vec<&Queued> = queue.iter().filter(|q| !matches!(&q.step, Step::Sql { text, .. } if guard.is_undo(text))).collect();
                let mut not_run: Vec<String> = mine.iter().filter_map(|q| if let Step::Sql { text, .. } = &q.step { Some(text.clone()) } else { None }).collect();
                // A split input's later statements stop too.
                let dropped = this.update(cx, |t, _| t.drop_rest()).unwrap_or_default();
                let left = mine.len() + dropped.len();
                not_run.extend(dropped);
                let count = not_run.len();
                let confirming = if guard.active() {
                    // A dry run never waits on a question (it shouldn't get
                    // one: run_sql runs past it or refuses).
                    _ = this.update(cx, |t, cx| t.drop_confirm(id, cx));
                    false
                } else {
                    this.update(cx, |t, _| t.note_left(id, left, &queue, not_run)).unwrap_or(false)
                };
                // A question stops the input: nothing after it runs, also
                // after the answer (phase 14 rule).
                let line = if confirming && count > 0 {
                    Some(not_run_line(count))
                } else if !confirming && left > 0 {
                    Some(format!("Stopped; the rest of the input was not run ({left} {}).", plural(left, "step", "steps")))
                } else {
                    None
                };
                if let Some(line) = line {
                    _ = this.update(cx, |t, cx| t.push_lines(id, vec![Line::muted(line)], Mark::Ok, cx));
                }
                break;
            }
        }
        if this.read_with(cx, |t, _| t.running.as_ref().is_none_or(|r| r.cancelling)).unwrap_or(true) {
            break;
        }
    }
    let undo = guard.pending_undo();
    if !undo.is_empty() && this.read_with(cx, |t, _| t.session_txn_open()).unwrap_or(false) {
        let line = Line::muted(guard.undo_line());
        _ = this.update(cx, |t, cx| t.push_lines(id, vec![line], Mark::Ok, cx));
        for text in undo {
            if run_step(this, id, Queued::typed(Step::Sql { text, expanded: false, output: None }), None, cx).await.is_none() {
                return;
            }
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

async fn attach(this: &WeakEntity<TerminalTab>, cx: &mut AsyncWindowContext) -> Option<Result<Option<Arc<UserSession>>, String>> {
    loop {
        match this.update(cx, |t, cx| t.run_session(cx)).ok()? {
            Attach::Ready(s) => return Some(Ok(Some(s))),
            Attach::Failed(m) => return Some(Err(m)),
            #[cfg(feature = "test-support")]
            Attach::Simulated => return Some(Ok(None)),
            Attach::Wait => {
                if this.read_with(cx, |t, _| t.running.as_ref().is_none_or(|r| r.cancelling)).unwrap_or(true) {
                    return Some(Err("Cancelled before the terminal's connection opened.".into()));
                }
                cx.background_executor().timer(OPEN_POLL).await;
            }
        }
    }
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
                cx.emit(TerminalEvent::EditInScratch { connection: t.connection, text });
                t.push_lines(id, vec![Line::muted(format!("Opened in the {name} scratch tab."))], Mark::Ok, cx);
            })
            .ok()?;
        }
        Step::File(op) => return run_file(this, id, &q, op, &resolve, token, cx).await,
    }
    Some(Flow::Next(Vec::new()))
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
    let session = match attach(this, cx).await? {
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
    // A dry run never runs what commits by itself (DDL on MySQL and Oracle,
    // …): it couldn't be rolled back. Refused before it is sent.
    let dry_added = this
        .read_with(cx, |t, _| t.blocks.iter().find(|b| b.id == id).and_then(|b| b.agent.as_ref()).filter(|a| a.dry_run).map(|a| a.added.clone()))
        .ok()?;
    if let Some(added) = &dry_added
        && let Some(why) = dry_undo::dry_run_refusal(text, engine, added)
    {
        push(this, id, vec![Line::new(LineKind::Refused, why)], Mark::Refused, cx)?;
        return Some(Flow::Stop);
    }
    // For a dry run's second try past the gate's question.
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
            let request = record::named(record::request(&title, token, q.file.clone()), q.name.as_ref(), reason);
            let (handle, done) = session.start_console_typed(text, typed.as_deref(), row_limit, request);
            let sent = Instant::now();
            this.update(cx, |t, _| {
                if let Some(r) = t.running.as_mut().filter(|r| r.block == id) {
                    r.handle = Some(handle);
                    r.sent.get_or_insert(sent);
                }
            })
            .ok()?;
            let answer = done.await;
            this.update(cx, |t, _| t.add_answered(id, sent.elapsed(), answer.as_ref().ok())).ok()?;
            match answer {
                Ok(g) => g,
                // The run was dropped before it finished (the tab closed).
                Err(_) => return Some(Flow::Stop),
            }
        }
        None => simulated(this, text, cx).await?,
    };
    let in_txn = session.as_ref().is_some_and(|s| s.snapshot().txn.is_some());
    match gated {
        Gated::Ran(r) => {
            let (mut lines, mut mark, mut on_error) = this.update(cx, |t, cx| t.take_result(id, &r, expanded, in_txn, cx)).ok()?;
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
                            let read = on_db(this, cx, async move { console::server_output(&s).await }).await?;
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
                            if let Ok(text) = on_db(this, cx, async move { console::describe(&s, &other, &f).await }).await?
                                && !text.is_empty()
                            {
                                lines.extend(text.lines().map(Line::out));
                            }
                        }
                    }
                }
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
            match on_error {
                OnError::Continue => Some(Flow::Next(Vec::new())),
                OnError::Stop { then } => {
                    if let (Some(end), Some(session)) = (then, &session) {
                        let sql = match end {
                            EndTxn::Commit => "COMMIT",
                            EndTxn::Rollback => "ROLLBACK",
                        };
                        let (handle, done) = session.start_console(sql, 0, record::request(&title, None, None));
                        let ended = done.await;
                        drop(handle);
                        if let Ok(Gated::Ran(r)) = ended {
                            this.update(cx, |t, _| t.add_server_time(id, r.elapsed)).ok()?;
                            let (lines, mark, _) = this.update(cx, |t, cx| t.take_result(id, &r, false, false, cx)).ok()?;
                            push(this, id, lines, mark, cx)?;
                        }
                    }
                    Some(Flow::Stop)
                }
            }
        }
        // A dry run is rolled back: it runs past "no WHERE" and EXPLAIN
        // ANALYZE as the token would, and is refused what commits by itself.
        // It never stops at a question (phase 14 QA).
        Gated::NeedsConfirmation(c) if dry_added.is_some() && !had_token =>match dry_undo::dry_run_question(&c.reasons) {
            dry_undo::DryQuestion::RunPast => Box::pin(run_sql(this, id, q, text, expanded, output_again, Some(c.token), cx)).await,
            dry_undo::DryQuestion::Refuse(why) => {
                push(this, id, vec![Line::new(LineKind::Refused, why)], Mark::Refused, cx)?;
                Some(Flow::Stop)
            }
        },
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
    loop {
        let header = format!("{} (every {})", chrono::Local::now().format("%a %d %b %Y %H:%M:%S"), crate::prompt::duration(every));
        push(this, id, vec![Line::muted(header)], Mark::Ok, cx)?;
        if let Flow::Stop = run_sql(this, id, q, text, expanded, None, None, cx).await? {
            return Some(Flow::Stop);
        }
        push(this, id, vec![Line::out("")], Mark::Ok, cx)?;
        cx.background_executor().timer(every).await;
        if this.read_with(cx, |t, _| t.running.as_ref().is_none_or(|r| r.cancelling || r.block != id)).unwrap_or(true) {
            return Some(Flow::Stop);
        }
    }
}

/// A catalog or session command, run with `describe`.
async fn run_meta(this: &WeakEntity<TerminalTab>, id: u64, meta: Meta, cx: &mut AsyncWindowContext) -> Option<Flow> {
    let session = match attach(this, cx).await? {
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
            let session = match attach(this, cx).await? {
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
            let req = record::request(&title, token, q.file.clone());
            let copied = on_db(this, cx, async move { console::copy_out(&session, &query, &format, req).await }).await?;
            match copied {
                Err(e) => push(this, id, format!("{e:#}").lines().map(|l| Line::new(LineKind::Error, l)).collect(), Mark::Error, cx)?,
                Ok(Gated::Ran(c)) => {
                    let summary = this.read_with(cx, |t, _| t.console.copied(c.rows, c.elapsed)).ok()?;
                    let mut lines: Vec<Line> = Vec::new();
                    match path.map(|p| resolve(&p)) {
                        // `to stdout`: the data in the block.
                        None => lines.extend(c.text.lines().map(Line::out)),
                        Some(path) => match files::write_text(&path, &c.text) {
                            Err(e) => {
                                push(this, id, failed(&path, e), Mark::Error, cx)?;
                                return Some(Flow::Stop);
                            }
                            Ok(()) => lines.push(Line::linked(
                                LineKind::Muted,
                                format!("Wrote {} {} to {}", c.rows, plural(c.rows as usize, "row", "rows"), path.display()),
                                path,
                            )),
                        },
                    }
                    lines.extend(summary.lines().map(Line::out));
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
            let session = match attach(this, cx).await? {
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
            let req = record::request(&title, token, q.file.clone());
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
