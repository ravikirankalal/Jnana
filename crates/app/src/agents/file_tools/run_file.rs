//! The `run_file` tool: runs a file (or one statement of it) in its tab as
//! the user's ⌘⇧↵ would, after the gates (keychain, connection, read only,
//! the write card), names the statements it runs, and puts the run's answer
//! together: what ran, what did not run and why, the commit held for the
//! user, how the writes were approved, and the open transaction.
//!
//! Not here: starting and watching the run (`segments.rs`), the answer's
//! parts (`answer.rs`, `unsent.rs`), what is asked of the user
//! (`confirm.rs`), settling the step later (`settle.rs`).

use std::time::Duration;

use gpui_kit::{AppContext as _, AsyncApp};
use serde_json::{Value, json};

use super::answer::{file_transaction, run_file_answer};
use super::left::{closed_before_the_run, say_left, tab_closed};
use super::confirm::{FileApproval, NOT_ASKED, approve_file_writes, file_confirm_outcome, file_stopped, statement_json};
use super::naming::{name_statements, names_json, names_landed};
use super::file_run::Which;
use super::segments::{CARD_CHANGED, KEPT_OUT, plan_segments, run_segments};
use super::settle::settle_when_ended;
use super::unsent::{WAITING_OUTCOME, connecting_answer, list_unsent_in_tab, still_to_run, unsent_cause, unsent_json};
use jnana_query::CardSql;

use super::{LOOK, RUN_WAIT, begin_step, calm_strip, changed_by_user, changed_lines, engine_of, file_connection_gone, finish, name_of, own_file, saw_text, set_queries, show};
use crate::agent_steps::{AgentState, AgentSteps};
use crate::agents::access::AgentAccess;
use crate::agents::errors::{Code, bad_args, busy, client_gone, err, window_gone};
use crate::agents::tools::{Res, USERS_TXN_OPEN, last_ending, say_nothing_ended, sleep, str_arg, uncommitted_elsewhere};
use crate::agents::{ClientId, Hub, Target};

/// Says on `out` that the file no longer holds what the card showed (`shown`
/// against `now`), so nothing (more: `ran_some`) was sent under that Allow.
/// `always`: the user chose Always allow on the same card, which stands.
fn say_card_changed(out: &mut Value, shown: &str, now: &str, ran_some: bool, always: bool) {
    let sent = if ran_some { "nothing more was sent (not_run)" } else { "nothing ran" };
    let stands = if always { " The user's Always allow stands; only this run didn't go." } else { "" };
    out["message"] = json!(format!("The file changed while the approval card waited, so it no longer holds what the user allowed: {sent}. Read it with read_file, then call run_file again.{stands}"));
    if let Some(mut changed) = changed_lines(shown, now) {
        changed["message"] = json!("Changed after the card was raised.");
        out["changed_under_card"] = changed;
    }
}

/// Runs the file (or statement `statement`, 1-based) in its tab, like
/// ⌘⇧↵; not on a read-only connection.
pub(super) async fn run_file(client: ClientId, args: &Value, t: &Target, cx: &mut AsyncApp) -> Res {
    let file = own_file(client, args, cx)?;
    let reason = str_arg(args, "reason").ok_or_else(|| bad_args("reason", "\"reason\" is required: one sentence the user reads in Activity"))?.to_string();
    // The tab's text is not the file's, and running would write names into
    // it: refused until the user has chosen between them.
    if cx.update(|cx| file.read(cx).asks_about_disk()) {
        show(&file, t, cx)?;
        return Err(super::changed_on_disk(&file, "nothing ran", cx));
    }
    // The connection waits for the macOS keychain: nothing can run, so no
    // card is shown and the answer says so at once, as run does (live
    // MariaDB retest: a card waited 10 minutes and never said why).
    let keychain = cx.update(|cx| {
        let connection = file.read(cx).connection(cx)?;
        let registry = jnana_connections::ConnectionRegistry::global(cx).read(cx);
        registry.waits_for_keychain(connection).then(|| registry.profile(connection).map(|p| p.display_name()).unwrap_or_default())
    });
    if let Some(name) = keychain {
        return Err(crate::agents::tools::keychain_wait_on(&name));
    }
    // An agent's call connects a connection that waits to be connected.
    if let Some(e) = crate::agents::reconnect::connect_tab(client, &file, &reason, t, cx).await {
        return Err(e);
    }
    // Stuck fix: a lost or connecting connection, or one that needs its
    // password, answers at once, the file's statements as not run.
    if let Some(answer) = cx.update(|cx| {
        let text = file.read(cx).sql(cx);
        crate::agents::session_state::tab_not_connected(&file, json!([{ "sql": text, "why": "not connected: nothing was sent" }]), cx)
    }) {
        return Ok(answer);
    }
    let access = cx.update(|cx| {
        let connection = file.read(cx).connection(cx)?;
        let profile = jnana_connections::ConnectionRegistry::global(cx).read(cx).profile(connection)?.clone();
        Some((crate::agents::access::access_of(&profile), profile.engine))
    });
    let statement = args.get("statement").and_then(Value::as_u64).map(|n| n as usize);
    // From a file that couldn't be read exactly, no statement holding such
    // letters is sent: a script stops before the first one.
    let unread = access.and_then(|(_, engine)| {
        cx.update(|cx| {
            let f = file.read(cx);
            let all = jnana_db::sql::split_statements_in(&f.sql(cx), engine, f.server_settings(cx));
            let chosen = match statement {
                Some(n) => n.checked_sub(1).filter(|k| all.get(*k).is_some_and(|sql| f.unreadable(sql))),
                None => all.iter().position(|sql| f.unreadable(sql)),
            };
            chosen.map(|k| (k, statement.is_some() || k == 0))
        })
    });
    if let Some((_, true)) = unread {
        return Err(err(Code::UnsavedChanges, jnana_query::UNREADABLE_STATEMENT));
    }
    // The user's Always allow for these writes, said in the answer.
    let mut always_allowed: Option<(jnana_db::AllowKind, String)> = None;
    // Approved on the card: the writes' kind and the card's Always allow.
    let mut on_card: Option<(Option<jnana_db::AllowKind>, Option<String>)> = None;
    // The statements the card covered.
    let covered: Vec<Value>;
    // The file as the card was raised for it, when the user's Allow lets
    // this run go: nothing else is sent under that Allow.
    let mut carded: Option<(String, CardSql)> = None;
    // A stop from here on keeps what is not yet sent.
    let ticket = cx.update(|cx| {
        let mut terminals = Hub::global(cx).read(cx).terminals(client);
        // Only the ones open now: closing one of them stops the run.
        let open = t.startup.read(cx).workspace().map(|w| w.read(cx).terminal_tabs()).unwrap_or_default();
        terminals.retain(|tab| open.contains(tab));
        crate::agents::halt::ticket(client, args, &terminals, Some(&file), cx)
    });
    // The tab's earlier writes of this agent were rolled back behind it:
    // its next write or COMMIT there is not sent (`unsaved`).
    let (writes, rolls_back, what) = cx.update(|cx| {
        let Some((_, engine)) = access else { return (false, false, String::new()) };
        let f = file.read(cx);
        let text = f.sql(cx);
        let chosen = match statement {
            Some(n) => jnana_db::sql::split_statements_in(&text, engine, f.server_settings(cx)).into_iter().nth(n.saturating_sub(1)).unwrap_or_default(),
            None => text,
        };
        (crate::agents::unsaved::changes_or_commits(&chosen, engine), crate::agents::unsaved::rolls_back(&chosen, engine), chosen)
    });
    if writes && let Some(e) = cx.update(|cx| crate::agents::unsaved::refuse(client, file.entity_id(), file.read(cx).connection(cx), &what, t, cx)) {
        return Err(e);
    }
    match access {
        // Reads run as they are. A write never runs unchecked: like
        // procedural code it waits for the user's Run it on the approval
        // card in the agent's terminal there.
        Some((AgentAccess::AskWrites, engine)) => {
            let text = cx.update(|cx| file.read(cx).sql(cx));
            let settings = cx.update(|cx| file.read(cx).server_settings(cx));
            let all = jnana_db::sql::split_statements_in(&text, engine, settings);
            let chosen: Vec<&String> = match statement {
                Some(n) => all.get(n.saturating_sub(1)).into_iter().collect(),
                None => all.iter().collect(),
            };
            // Each chosen statement with its number (1-based) in the file.
            let numbered: Vec<(usize, &String)> = match statement {
                Some(n) => all.get(n.saturating_sub(1)).map(|s| (n, s)).into_iter().collect(),
                None => all.iter().enumerate().map(|(i, s)| (i + 1, s)).collect(),
            };
            // A statement no server can parse (`SELEC 1`) is no write to
            // ask about: the server's error comes back (live MariaDB retest).
            // Nor is ROLLBACK / COMMIT (transaction control; COMMIT still
            // waits under Confirm commits, by the tab's rules).
            // Reads by their words that may still change something ask too.
            let connection = cx.update(|cx| file.read(cx).connection(cx).and_then(|id| jnana_connections::ConnectionRegistry::global(cx).read(cx).connection(id)));
            let hidden: Vec<String> = match connection {
                Some(connection) => {
                    let statements: Vec<String> = chosen.iter().map(|s| s.to_string()).collect();
                    let found = jnana_ui::on_tokio(cx, async move { connection.unproven_writes(&statements, None).await }).await;
                    found.into_iter().map(|h| h.statement).collect()
                }
                None => Vec::new(),
            };
            let asks = |s: &str| {
                hidden.iter().any(|h| h.as_str() == s)
                    || !jnana_db::gate::is_plain_read(s, engine) && !crate::agents::approval::unparsable(s, engine) && !crate::agents::approval::transaction_control(s, engine)
            };
            // Jnana's own questions (no WHERE, TRUNCATE, one that commits by
            // itself) never apply to an agent's statement: the one card
            // covers every write chosen, and the file runs to its end.
            // Nothing from a SQL*Plus command on is sent, so none of it is
            // asked about.
            let sent = |s: &str| engine != jnana_db::Engine::Oracle || jnana_db::console::sqlplus_command(s).is_none();
            // Nor from a statement with unread letters on (#246): the card
            // shows only what will run.
            let readable = unread.map_or(usize::MAX, |(k, _)| k);
            let writes: Vec<&str> = chosen.iter().take(readable).take_while(|s| sent(s)).filter(|s| asks(s)).map(|s| s.as_str()).collect();
            // The statements the one card covers (the writes together).
            covered = numbered.iter().take(readable).take_while(|(_, s)| sent(s)).filter(|(_, s)| asks(s)).map(|(n, s)| statement_json(*n, s, engine)).collect();
            if !writes.is_empty() {
                let reason = str_arg(args, "reason").unwrap_or("").to_string();
                match approve_file_writes(client, &file, &writes, engine, &reason, args, t, cx).await? {
                    FileApproval::Stopped(reply) => {
                        // Every statement, each with why it didn't run.
                        let all_chosen: Vec<Value> = numbered
                            .iter()
                            .map(|(n, s)| {
                                let mut v = statement_json(*n, s, engine);
                                v["why"] = json!(match () {
                                    // Withdrawn (its tab closed, a stop): the
                                    // user answered nothing.
                                    _ if reply["status"] == "cancelled" => "the approval card was cancelled, so nothing ran",
                                    _ if asks(s) && *n <= readable => "on the card the user answered",
                                    _ => "the card comes before anything in the file runs",
                                });
                                v
                            })
                            .collect();
                        let mut out = file_stopped(client, args, &file, reply, &covered, all_chosen, &reason, cx);
                        if let Some(users) = cx.update(|cx| changed_by_user(&file, cx)) {
                            out["changed_by_user"] = users;
                        }
                        return Ok(out);
                    }
                    FileApproval::Approved { kind, always_since, .. } => {
                        carded = Some((text.clone(), CardSql::new(&text, statement, engine)));
                        on_card = Some((kind, always_since));
                    }
                    FileApproval::AlwaysAllowed { kind, since } => always_allowed = Some((kind, since)),
                    FileApproval::NoCard => {}
                }
            }
        }
        _ => {
            return Err(err(
                Code::ReadOnly,
                "this connection is read only, so a file's writes can't run here. Run its reads in your terminal with run, or hand a write to the user with ask_to_run.",
            ));
        }
    }
    let wait = Duration::from_millis(args.get("wait_ms").and_then(Value::as_u64).unwrap_or(RUN_WAIT.as_millis() as u64));
    let (running, paging, count, name, before) = cx.update(|cx| {
        let f = file.read(cx);
        (f.is_running(), f.is_paging(cx), f.statement_count(), name_of(&file, cx), f.messages().len())
    });
    if running {
        return Err(busy("the file is running; wait for it"));
    }
    if paging {
        return Err(busy("the file's tab is still loading more rows, so nothing ran; wait for them, or the user can stop it with Esc"));
    }
    if cx.update(|cx| file.read(cx).users_run_waits()) {
        return Err(busy("the user's run in this file waits for its connection, so nothing ran; wait for it"));
    }
    // A tab that lost its session sends nothing: said, never taken as a run.
    if let Some(why) = cx.update(|cx| file.update(cx, |f, cx| f.hold_send(cx))) {
        return Err(busy(&format!("{why}, so nothing ran; call again once the tab has reconnected")));
    }
    if let Some(n) = statement
        && (n == 0 || n > count)
    {
        return Err(bad_args("statement", format!("the file has {count} statements; \"statement\" is 1-based")));
    }
    // An agent sends nothing into your transaction, reads too.
    let (first, last) = statement.map_or((1, count), |n| (n, n));
    if cx.update(|cx| file.read(cx).agent_kept_out(first, last, cx)) {
        let why = if cx.update(|cx| file.read(cx).users_ran_in_agents_txn()) { crate::agents::tools::TAKEN } else { KEPT_OUT };
        // Seen as a refused run in a terminal is: its own line, not run.
        let (_, ix) = begin_step(client, &file, &format!("Run {name}"), &reason, super::IN_FILE, AgentState::Idle, cx)?;
        finish(&file, ix, Some(USERS_TXN_OPEN.into()), cx);
        return Err(err(Code::NeedsUser, format!("{why}: nothing was run. Run it in a terminal of your own (run with connection), or call wait_transaction.")));
    }
    // Closed while the card waited: nothing is written into it or sent.
    if cx.update(|cx| tab_closed(&file, t, cx)) {
        let chosen = cx.update(|cx| {
            let text = file.read(cx).sql(cx);
            let engine = file.read(cx).connection(cx).and_then(|id| jnana_connections::ConnectionRegistry::global(cx).read(cx).profile(id).map(|p| p.engine));
            let Some(engine) = engine else { return Vec::new() };
            jnana_db::sql::split_statements_in(&text, engine, file.read(cx).server_settings(cx))
                .iter()
                .enumerate()
                .filter(|(i, _)| statement.is_none_or(|n| n == i + 1))
                .map(|(i, s)| statement_json(i + 1, s, engine))
                .collect()
        });
        return Ok(closed_before_the_run(chosen));
    }
    // Phase 12: one name per statement that runs (one already named in the
    // file needs none), written above it before the run.
    let engine = engine_of(&file, cx).ok_or_else(file_connection_gone)?;
    // The file's statements are numbered as its session reads them.
    let settings = cx.update(|cx| file.read(cx).server_settings(cx));
    // Shown as "by X" / "Named by X": the registered name (QA).
    let agent = cx.update(|cx| Hub::global(cx).read(cx).agent_label(client)).ok_or_else(client_gone)?;
    // Edited while the card waited: nothing is written into it or sent. (The
    // tab asks again as it sends, after any wait for its connection.)
    if let Some((shown, card)) = &carded
        && cx.update(|cx| {
            file.update(cx, |f, cx| {
                f.hold_to_card(Some(card.clone()));
                f.refuse_off_card(cx)
            })
        })
    {
        show(&file, t, cx)?;
        let chosen: Vec<Value> = jnana_db::sql::split_statements_in(shown, engine, settings)
            .iter()
            .enumerate()
            .filter(|(i, _)| statement.is_none_or(|n| n == i + 1))
            .map(|(i, s)| {
                let mut v = statement_json(i + 1, s, engine);
                v["why"] = json!(CARD_CHANGED);
                v
            })
            .collect();
        let reply = json!({ "status": "not_run", "approved_on_card": true });
        let mut out = file_stopped(client, args, &file, reply, &covered, chosen, &reason, cx);
        let now = cx.update(|cx| file.read(cx).sql(cx));
        say_card_changed(&mut out, shown, &now, false, on_card.as_ref().is_some_and(|c| c.1.is_some()));
        return Ok(out);
    }
    // Changed on disk while the card waited: as above.
    if cx.update(|cx| file.read(cx).asks_about_disk()) {
        show(&file, t, cx)?;
        return Err(super::changed_on_disk(&file, "nothing ran", cx));
    }
    // The user's edits since the agent saw the file: this run is of them.
    let users = cx.update(|cx| changed_by_user(&file, cx));
    let text_now = cx.update(|cx| file.read(cx).sql(cx));
    let all = jnana_db::sql::split_with_ranges_in(&text_now, engine, settings);
    let chosen: Vec<usize> = match statement {
        Some(n) => vec![n],
        None => (1..=all.len()).collect(),
    };
    let nameable: Vec<std::ops::Range<usize>> = chosen
        .iter()
        .filter_map(|n| all.get(n - 1).cloned())
        // The terminal's rule, as `names::nameable`: a statement Jnana
        // can't name still takes one; commands take none.
        .filter(|r| text_now.get(r.clone()).is_some_and(|s| !s.trim().is_empty() && !jnana_terminal::names::is_command(s)))
        .collect();
    let sent = crate::agents::names::sent(args);
    if !nameable.is_empty() && sent.len() > nameable.len() {
        let chosen_text: String = chosen.iter().filter_map(|n| all.get(n - 1)).filter_map(|r| text_now.get(r.clone())).collect::<Vec<_>>().join(";\n");
        return Err(crate::agents::names::extra(nameable.len(), sent.len(), &crate::agents::names::commands_in(&chosen_text, engine)));
    }
    // 14c: the names sent, in order; a statement with its own `-- jnana:`
    // name keeps it; the rest get Jnana's.
    let mut starts: Vec<(usize, String)> = Vec::new();
    let mut jnana_named: Vec<String> = Vec::new();
    for (i, r) in nameable.iter().enumerate() {
        let given = sent.get(i).filter(|s| !s.is_empty());
        match (given, jnana_db::names::above(&text_now, r.start, engine).0) {
            (Some(n), _) => starts.push((r.start, n.clone())),
            (None, jnana_db::names::Above::Jnana(_)) => {}
            (None, _) => {
                let taken: Vec<String> = starts.iter().map(|(_, n)| n.clone()).collect();
                let n = crate::agents::names::distinct(crate::agents::names::generated(text_now.get(r.clone()).unwrap_or_default(), engine, i), &taken);
                jnana_named.push(n.clone());
                starts.push((r.start, n));
            }
        }
    }
    let answers = name_statements(&file, &starts, &agent, &jnana_named, t, cx)?;
    // Phase 23 (QA Run 23, defect 4): the run reads who named each statement
    // from History, where those names are still queued: wait for them, or
    // one run is stored under three authors.
    names_landed(cx).await;
    show(&file, t, cx)?;
    let title = match statement {
        Some(n) => format!("Ran statement {n} of {name}"),
        None => format!("Ran {name}"),
    };
    let (step, ix) = begin_step(client, &file, &title, &reason, "is running this file. Results show below, and what didn't run shows in the tab's Activity.", AgentState::Working("Running a file".into()), cx)?;
    crate::agents::record::claim_file(args, &file, ix, cx);
    let named_text = cx.update(|cx| file.read(cx).sql(cx));
    // Name lines added above statements move the lines below them.
    let name_lines = |text: &str| text.lines().filter(|l| l.trim_start().starts_with("-- jnana:")).count();
    let moved = name_lines(&named_text).saturating_sub(name_lines(&text_now));
    cx.update(|cx| saw_text(&file, cx));
    // The file session's open transaction before the run, for what a
    // ROLLBACK in it undid (explore-pg trace: it said "0 rows changed"),
    // and for a COMMIT that has nothing to end.
    let open_before = cx.update(|cx| {
        let key = file.read(cx).session_key(cx)?;
        let registry = jnana_connections::ConnectionRegistry::global(cx).read(cx);
        registry.txn(key).map(|t| ((!t.uncounted()).then(|| t.writes.len()), t.rows_changed))
    });
    set_queries(&file, ix, crate::agents::names::listed(&named_text, engine, Some(&chosen)), cx);
    cx.update_window(t.window, |_, window, cx| {
        file.update(cx, |f, cx| match statement {
            Some(n) => f.reveal_statement(n, window, cx),
            None => {
                let lines = f.sql(cx).lines().count().max(1);
                f.reveal_lines(1, lines, window, cx)
            }
        })
    })
    .map_err(window_gone)?;
    sleep(cx, LOOK).await;
    let _ = before;
    // The user's rule: Jnana's own questions (no WHERE, TRUNCATE, one that
    // commits by itself) never apply to an agent's statement, files
    // included; the write card or Always allow writes decides. Each
    // statement the tab could ask about is sent already answered, alone;
    // the rest run in one go between them, and the file runs to its end.
    let named_text = cx.update(|cx| file.read(cx).sql(cx));
    let statements = jnana_db::sql::split_statements_in(&named_text, engine, settings);
    let segments = match unread {
        // The statements before it, never as the whole script.
        Some((k, _)) => plan_segments(None, &statements[..k.min(statements.len())], engine)
            .into_iter()
            .map(|which| if matches!(which, Which::Script) { Which::Range(1, k) } else { which })
            .collect(),
        None => plan_segments(statement, &statements, engine),
    };
    let request = args.get("_request").and_then(Value::as_str).map(str::to_string);
    // Where Activity's log stood before this run: its step's last word is
    // read from what the run logged after it (settle_when_ended).
    let log_mark = cx.update(|cx| jnana_connections::StatementLog::try_global(cx).map_or(0, |l| l.read(cx).activity().last_seq()));
    // Asked before each part is sent: a rollback that came since the call
    // began keeps the rest back.
    let halted = |cx: &gpui_kit::App| {
        ticket.stopped(t, cx).or_else(|| {
            let f = file.read(cx);
            (writes && (f.txn_gone() || crate::agents::unsaved::pending(client, file.entity_id(), f.connection(cx), t, cx))).then_some(crate::agents::unsaved::REST_NOT_SENT)
        })
    };
    cx.update(|cx| {
        if !writes && !rolls_back {
            return;
        }
        let key = file.read(cx).own_session_key(cx);
        // The session holds it to what it builds on, as it takes each part;
        // not a run that ends that one itself.
        let builds = crate::agents::unsaved::builds_on(client, key, cx).filter(|_| writes && !rolls_back);
        file.update(cx, |f, _| f.set_needs_txn(builds));
        crate::agents::unsaved::sending(client, file.entity_id(), key, &what, engine, cx);
    });
    let card = carded.as_ref().map(|(_, card)| card);
    // The parts are the agent's runs, under its name (a code run's step has
    // said its own).
    let noted = cx.update(|cx| {
        let note = crate::agents::table_tools::run_note(client, args, cx);
        file.update(cx, |f, _| (!f.has_agent_note()).then(|| f.set_agent_note(note)))
    });
    let all = run_segments(&file, segments, &statements, request, &name, &reason, card, wait, &halted, t.window, cx).await;
    if noted.is_some() {
        cx.update(|cx| file.update(cx, |f, _| f.set_agent_note(None)));
    }
    // The session refused a part: what it builds on was rolled back as it
    // was sent.
    let refused = cx.update(|cx| {
        let refused = file.read(cx).txn_gone();
        file.update(cx, |f, _| f.set_needs_txn(None));
        refused
    });
    cx.update(|cx| {
        // A tab takes its session as it first runs: noted on it then.
        if writes {
            let going = all.as_ref().is_ok_and(|all| all.timed_out);
            crate::agents::unsaved::ran(client, file.entity_id(), file.read(cx).own_session_key(cx), going, cx);
        }
    });
    let mut all = all?;
    // What came before ran; the rest is listed as not run.
    if let Some((k, _)) = unread
        && all.unsent.is_none()
    {
        all.halted = Some(jnana_query::UNREADABLE_STATEMENT);
        all.unsent = Some(k + 1);
    }
    let timed_out = all.timed_out;
    // The row says how many statements failed ("1 failed").
    // (Not the statement a closed tab cancelled.)
    let failed = if all.left.is_some() { 0 } else { all.ran.iter().filter(|r| r.body == "error").count() as u32 };
    cx.update(|cx| {
        let Some(connection) = file.read(cx).connection(cx) else { return };
        AgentSteps::global(cx).update(cx, |s, cx| s.update(connection, ix, |e| e.failed_statements = Some(failed), cx));
    });
    let out = cx.update(|cx| {
        let named_now = file.read(cx).sql(cx);
        run_file_answer(step, timed_out, &all.ran, all.shown_ix, all.result.clone(), all.error_text.as_deref(), all.messages.clone(), &named_now, super::naming::Cut { engine, settings })
    });
    let mut out = out;
    let ran_ix = |ix: usize| all.ran.iter().any(|r| r.statement == Some(ix) && r.body != "pending");
    if let Some((k, asked)) = all.dialog {
        // The tab asked after all (its state changed under the run): what
        // the user answered, said as it happened.
        let not_run: Vec<String> = if statement.is_some() { Vec::new() } else { statements.iter().enumerate().skip(k).filter(|(ix, _)| !ran_ix(*ix)).map(|(_, s)| s.clone()).collect() };
        file_confirm_outcome(&mut out, k, statements.get(k - 1).map_or("", String::as_str), Some(asked), ran_ix(k - 1), not_run);
    } else {
        // Never left out (live MariaDB retest: no confirmation at all).
        out["confirmation"] = json!({ "statement": null, "sql": null, "answer": "not_asked", "note": NOT_ASKED });
        // A failure or the wait ending stops the run between its parts:
        // what was never sent is listed, never left out.
        // Why the rest wasn't sent, as the tab's rows will say it.
        let notes = cx.update(|cx| file.read(cx).not_sent_notes());
        let unsent = unsent_json(&statements, &all, unsent_cause(&all, &notes));
        // Nothing ran and the tab says why (Couldn't connect, …): the agent
        // is told what the user reads, in the panel's own words, and that
        // nothing was sent (QA run 24: a connect failure answered with the
        // driver's line alone, and no not_run).
        if all.ran.is_empty() && all.error_text.is_some()
            && let Some(n) = notes.iter().find(|n| !n.not_run)
        {
            out["nothing_sent"] = json!(true);
            out["not_sent"] = json!({ "title": n.title, "sentence": n.sentence });
            out["message"] = json!(format!("{}. {}", n.title.trim_end_matches('.'), n.sentence));
        }
        if !unsent.is_empty() {
            out["not_run"] = json!(unsent);
        }
        // The user is told the same in the tab's Activity, also for the
        // parts run_file never sent, which the tab never ran (phase 23).
        cx.update(|cx| list_unsent_in_tab(&file, &statements, &all, cx));
    }
    // A SQL*Plus command counts as a failed statement would, with what
    // helps.
    if let Some(stop) = &all.sqlplus {
        let said = format!("{} {}", stop.title, stop.help).trim_end().to_string();
        let failed = out["failed"].as_u64().unwrap_or(0) + 1;
        out["status"] = json!(if all.ran.iter().any(|r| r.body != "error") { "completed_with_errors" } else { "failed" });
        out["failed"] = json!(failed);
        out["message"] = json!(said);
        out["error"] = json!({ "code": Code::BadArgs.word(), "message": said });
    }
    // A stop kept a part back: said at the top, never "done".
    if let Some(why) = all.halted {
        out["status"] = json!("cancelled");
        out["message"] = json!(format!("Stopped before all of it was sent: {why}. The statements in not_run never reached the server and won't be sent later."));
    }
    // wait_ms ended inside a part: the part goes on, so the statements
    // after the slow one still run. Listed with the statements, never in
    // not_run, and said (QA run 24: the answer named neither, then they
    // ran).
    let queued = still_to_run(&statements, &all);
    if let (Some(first), Some(last)) = (queued.first(), queued.last()) {
        let (a, b) = (first["statement"].clone(), last["statement"].clone());
        if let Some(ss) = out["statements"].as_array_mut() {
            ss.extend(queued.iter().cloned());
        }
        out["part_continues"] = json!({
            "through": b,
            "message": if a == b {
                format!("Statement {a} is still to run: this part of the file continues after the running statement, so it runs without another call.")
            } else {
                format!("Statements {a} to {b} are still to run: this part of the file continues after the running statement, so they run without another call.")
            },
        });
    }
    // wait_ms ended while a part still waited for its connection: nothing
    // of it started, so it is neither running nor not run. Said as it is,
    // with each of its statements, and never "running".
    if let Some((first, last)) = all.connecting {
        connecting_answer(&mut out, &statements, &all, first, last);
        if carded.is_some() {
            out["unless_the_file_changes"] = json!("You were allowed on the card for the file as it is now: if it changes before the connection opens, nothing is sent.");
        }
    }
    // A part found the file changed under the card as it came to be sent.
    if all.halted == Some(CARD_CHANGED) {
        let now = cx.update(|cx| file.read(cx).sql(cx));
        if all.ran.is_empty() {
            out["status"] = json!("not_run");
        }
        if let Some(not_run) = out["not_run"].as_array_mut() {
            not_run.iter_mut().for_each(|n| n["why"] = json!(CARD_CHANGED));
        }
        say_card_changed(&mut out, &named_text, &now, !all.ran.is_empty(), on_card.as_ref().is_some_and(|c| c.1.is_some()));
    }
    // The user closed the tab (or disconnected) while it ran: said last
    // about the statements, over "done" or "still running".
    if let Some(left) = all.left {
        say_left(&mut out, left, &all, open_before.is_some());
    }
    out["naming"] = names_json(&answers, &jnana_named);
    // The agent's COMMIT was held, as the open transaction holds the user's
    // writes too (never sent behind the user's back): it and the statements
    // after it are listed as not run.
    if let Some(h) = &all.held {
        let mut not_run: Vec<Value> = vec![json!({ "statement": h.statement + 1, "sql": h.sql, "why": "the transaction is the user's to end, so this COMMIT is held for their Commit bar" })];
        not_run.extend(
            statements
                .iter()
                .enumerate()
                .skip(h.statement + 1)
                .take(h.rest)
                .map(|(ix, s)| json!({ "statement": ix + 1, "sql": s, "why": "after the held COMMIT: the file run stopped there" })),
        );
        if let Some(earlier) = out.get("not_run").and_then(Value::as_array) {
            for e in earlier {
                if !not_run.iter().any(|n| n["sql"] == e["sql"]) {
                    not_run.push(e.clone());
                }
            }
        }
        out["not_run"] = json!(not_run);
        out["commit"] = json!({
            "statement": h.statement + 1,
            "sql": h.sql,
            "held": true,
            "status": "waits_for_user",
            "message": "The open transaction is the user's to end, so your COMMIT wasn't run (nor anything after it): it waits for the user's Commit. Call wait_transaction with this file.",
            "next": "wait_transaction",
        });
        // Never "done" while something waits for the user (#231). A failure
        // or a Stop keeps its own word: `commit` says the rest.
        if out["status"] == json!("done") {
            out["status"] = json!("waits_for_user");
            out["message"] = out["commit"]["message"].clone();
        }
    }
    if let Some((kind, since)) = &always_allowed {
        out["by"] = json!("always_allow");
        out["always_allowed"] = json!({
            "kind": kind.word(),
            "since": since,
            "message": format!("Its writes ran without the approval card: the user chose Always allow your {} on this connection ({}).", kind.word(), crate::agents::tools::since_word(since)),
            // What it covered, as a card would have (explore-pg trace).
            "covered": covered,
        });
        out["kind"] = json!(kind.word());
    }
    // Every kind the writes are, not null while card_covered has kinds
    // (explore-pg trace).
    let kinds: Vec<Value> = {
        let mut k: Vec<Value> = covered.iter().map(|c| c["kind"].clone()).filter(|k| !k.is_null()).collect();
        k.dedup();
        k
    };
    if !kinds.is_empty() {
        out["kinds"] = json!(kinds);
    }
    // Shown on the card and approved there (live Oracle retest: run_file
    // never said so), with the statements the one card covered.
    if let Some((kind, always_since)) = &on_card {
        out["by"] = json!("user_on_card");
        out["approved_on_card"] = json!(true);
        // The card's kind, else the first write's (never null while
        // card_covered names kinds).
        out["kind"] = kind.map(|k| json!(k.word())).or_else(|| covered.iter().map(|c| c["kind"].clone()).find(|k| !k.is_null())).unwrap_or(Value::Null);
        out["card_covered"] = json!(covered);
        if let (Some(kind), Some(since)) = (kind, always_since) {
            out["always_allow"] = json!({
                "on": true,
                "kind": kind.word(),
                "since": since,
                "message": format!("The user approved these on the card and chose Always allow your {} on this connection ({}): from now on they run without asking. They can revoke it at any time.", kind.word(), crate::agents::tools::since_word(since)),
            });
        }
    } else if always_allowed.is_none() && !covered.is_empty() {
        out["approved_on_card"] = json!(false);
    }
    let outcome = if all.halted == Some(crate::agents::unsaved::REST_NOT_SENT) {
        "not run: its earlier changes were rolled back".to_string()
    } else if all.halted == Some(CARD_CHANGED) {
        if all.ran.is_empty() { "not run: the file changed".to_string() } else { "stopped: the file changed".to_string() }
    } else if all.halted.is_some_and(|why| why.starts_with("the tab ")) {
        if all.ran.is_empty() { "not run: session lost".to_string() } else { "stopped: session lost".to_string() }
    } else if all.halted.is_some() && out["status"] == json!("cancelled") {
        // A part kept back: never "done".
        if all.ran.is_empty() { "not run".to_string() } else { "stopped".to_string() }
    } else if all.left.is_some() && out["status"] == json!("cancelled") {
        "stopped".to_string()
    } else if all.left.is_some() && out["status"] == json!("unknown") {
        "outcome unknown".to_string()
    } else if all.connecting.is_some() {
        WAITING_OUTCOME.to_string()
    } else if timed_out {
        "still running".to_string()
    } else if out["status"] == json!("declined") {
        "cancelled at the confirmation".to_string()
    } else if out["status"] == json!("no_answer") || out["status"] == json!("waits_for_user") {
        "waits for the user".to_string()
    } else if out["status"] == json!("nothing_to_commit") {
        "nothing to commit".to_string()
    } else if out["failed"].as_u64().unwrap_or(0) > 0 {
        "failed".to_string()
    } else {
        "done".to_string()
    };
    // Writes that wait for Commit in the file's session aren't saved yet.
    let mut out = out;
    if !timed_out {
        let txn = cx.update(|cx| {
            let key = file.read(cx).session_key(cx);
            if let Some(key) = key {
                crate::agents::wait_tools::note_file_session(file.entity_id(), key, cx);
            }
            crate::agents::tools::transaction_of_file(file.read(cx), cx)
        });
        let id = file.entity_id().as_u64();
        out["transaction"] = file_transaction(txn, id);
        // A statement that commits by itself (DDL) left nothing open.
        let implicit = out["statements"].as_array().is_some_and(|ss| {
            ss.iter().any(|s| {
                s["status"] == "done"
                    && s["sql"].as_str().is_some_and(|q| matches!(jnana_db::irreversible(q, engine), Some(jnana_db::Irreversible::Commits(_))))
            })
        });
        crate::agents::tools::say_committed(&mut out, implicit);
        let ran: Vec<String> = out["statements"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|s| s["status"] == "done")
            .filter_map(|s| s["sql"].as_str().map(str::to_string))
            .collect();
        crate::agents::tools::say_at_once(&mut out, engine, ran.iter().map(String::as_str));
        // A ROLLBACK that ran says what it undid, not its "0 rows".
        if let Some((writes, rows)) = open_before
            && let Some(ss) = out["statements"].as_array_mut()
        {
            for s in ss.iter_mut().filter(|s| s["status"] == "done" && s["sql"].as_str().is_some_and(|q| q.trim_start().to_ascii_uppercase().starts_with("ROLLBACK") && !q.to_ascii_uppercase().contains(" TO "))) {
                s["rolled_back"] = json!({ "writes": writes, "rows_changed": rows });
                s["note"] = json!(match writes {
                    Some(0) if crate::agents::wait_tools::zero_is_unknown(engine) => format!("Rolled back the open transaction: {}.", crate::agents::wait_tools::WRITES_UNKNOWN),
                    Some(0) => "Rolled back the open transaction: it held no writes, so nothing was undone.".to_string(),
                    Some(n) => format!("Rolled back {n} write{} ({} changed): none of it is saved.", if n == 1 { "" } else { "s" }, jnana_terminal::write_report::rows_word(rows)),
                    None => "Rolled back the open transaction and the writes Jnana couldn't count in it: none of it is saved.".to_string(),
                });
            }
        }
        // A COMMIT or ROLLBACK with nothing open in this tab ended nothing,
        // though the server took it: each tab has its own transaction.
        let ran = || all.ran.iter();
        if open_before.is_none()
            && out["transaction"]["open"] == json!(false)
            && ran().all(|r| last_ending(&r.sql).is_some() || jnana_db::gate::is_plain_read(&r.sql, engine))
            && let Some(ending) = ran().rev().filter(|r| r.body != "error").find_map(|r| last_ending(&r.sql))
        {
            if let Some(ss) = out["statements"].as_array_mut() {
                for s in ss.iter_mut().filter(|s| s["status"] == "done" && s["sql"].as_str().is_some_and(|q| last_ending(q).is_some())) {
                    s["message"] = json!("No transaction was open in this tab, so this ended nothing.");
                }
            }
            let only = ran().all(|r| last_ending(&r.sql).is_some());
            cx.update(|cx| {
                let here = file.read(cx).session_key(cx);
                let elsewhere = uncommitted_elsewhere(client, here, ending, cx);
                say_nothing_ended(&mut out, ending, only, elsewhere);
            });
        }
    }
    if let Some(users) = users {
        out["changed_by_user"] = users;
    }
    if moved > 0 {
        out["lines_moved"] = json!(format!("Jnana added {moved} -- jnana: name line(s), so lines below moved: read_file before edit_file."));
    }
    // A held COMMIT's line says how its transaction ended, once it does.
    let waiting = outcome == "waits for the user" && all.held.is_some();
    finish(&file, ix, Some(outcome), cx);
    if waiting {
        cx.update(|cx| {
            let f = file.read(cx);
            // The session its run used: a file tab may have given it back.
            if let (Some(key), Some(connection)) = (f.own_session_key(cx), f.connection(cx)) {
                crate::agents::held_commits::waits(key, connection, ix, "waits for the user", cx);
            }
        });
    }
    if timed_out {
        // The statement the step's last word waits on: the one running, or
        // the first of the part still waiting for its connection.
        let slow = match all.connecting {
            Some((first, _)) => statements.get(first - 1).cloned(),
            None => all.ran.iter().find(|r| r.body == "pending").and_then(|r| r.statement).and_then(|i| statements.get(i).cloned()),
        };
        settle_when_ended(&file, ix, log_mark, slow, cx);
    }
    calm_strip(client, &file, step, cx);
    // Rolled back behind the run as it came to a part: thrown, as a call
    // that began after it would be, with what did and didn't go.
    if refused {
        // The end's own event may still be on its way here.
        for _ in 0..20 {
            if cx.update(|cx| crate::agents::unsaved::pending(client, file.entity_id(), file.read(cx).connection(cx), t, cx)) {
                break;
            }
            sleep(cx, Duration::from_millis(50)).await;
        }
    }
    if (refused || all.halted == Some(crate::agents::unsaved::REST_NOT_SENT))
        && let Some(mut e) = cx.update(|cx| crate::agents::unsaved::refuse(client, file.entity_id(), file.read(cx).connection(cx), &what, t, cx))
    {
        if let (Some(extra), Value::Object(mut told)) = (e.extra.take(), out) {
            told.remove("message");
            if let Value::Object(extra) = extra {
                told.extend(extra.into_iter().filter(|(k, _)| k != "not_run"));
            }
            e.extra = Some(Value::Object(told));
        }
        return Err(e);
    }
    Ok(out)
}
