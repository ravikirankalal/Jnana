//! Phase 14h: `check { sql, connection | terminal }`. What each statement
//! would need before it runs, by the agent's access there, Production and
//! Confirm commits, without running anything (E10: agents learned it only
//! by running, and batches stopped partway). `batch` checks its run steps
//! the same way before the first one runs.

use super::access::AgentAccess;
use jnana_db::{CheckKind, Engine, Environment};
use serde_json::{Value, json};

use super::errors::{AgentError, Code, bad_args, err};
use super::tools::{Res, readable_terminal, resolve_connection, str_arg};
use super::{ClientId, Target};

pub const TOOLS: [&str; 1] = ["check"];

pub(super) async fn run(client: ClientId, tool: &str, args: &Value, t: &Target, cx: &mut gpui_kit::AsyncApp) -> Option<Res> {
    Some(match tool {
        "check" => check(client, args, t, cx).await,
        _ => return None,
    })
}

/// What a connection's rules are, for [`verdict`].
#[derive(Clone, Copy, Debug)]
pub struct Rules {
    pub engine: Engine,
    /// The server as the user knows it (MariaDB on a MySQL-protocol
    /// connection, once a connect said so), for the wording.
    pub mark: jnana_db::EngineMark,
    pub access: AgentAccess,
    /// The user always allows this agent's writes here (its card's Always
    /// allow, Production too since 16 Dec): they run without the card.
    pub always_writes: bool,
    pub production: bool,
    pub confirms_commits: bool,
    /// The session of the agent's terminal there, as the gate sees it (its
    /// open transaction and writes): a statement that commits by itself
    /// would commit that transaction first.
    pub gate: jnana_db::gate::GateState,
}

/// One statement's verdict.
#[derive(Clone, Debug, PartialEq)]
pub struct Verdict {
    pub kind: CheckKind,
    pub allowed: bool,
    /// nothing | approval | ask_to_run (never confirm: Jnana's own
    /// questions never apply to an agent's statement)
    pub needs: &'static str,
    pub why: Option<String>,
    /// The refusal's code when not allowed.
    pub code: Option<Code>,
}

/// What `sql` (one statement) needs under `rules`.
pub fn verdict(sql: &str, rules: Rules) -> Verdict {
    let kind = jnana_db::check_kind(sql, rules.engine);
    let ok = |needs: &'static str, why: Option<String>| Verdict { kind, allowed: true, needs, why, code: None };
    let refuse = |code: Code, why: String| Verdict { kind, allowed: false, needs: "ask_to_run", why: Some(why), code: Some(code) };
    // PostgreSQL statements that can't run inside a transaction: refused
    // while one is open; outside one they take effect at once (below).
    if (rules.gate.txn.is_some() || rules.gate.open.is_some())
        && let Some(verb) = jnana_db::gate::refused_in_txn(sql, rules.engine)
    {
        return refuse(Code::TransactionOpen, format!("{verb} can't run inside a transaction, and one is open here: COMMIT or ROLLBACK first"));
    }
    // A procedural block or a procedure call may write whatever its
    // statements say (a COMMIT inside, autonomous transactions, sequences,
    // packages' side effects), so it is a write for the user to decide.
    if let Some(what) = procedural_kind(sql, rules.engine) {
        let why = format!("{what} may write or commit inside it, whatever its statements say");
        return match rules.access {
            AgentAccess::ReadOnly => refuse(Code::ReadOnly, "this connection is read only: your writes are refused here (ask_to_run only if you want the user to run it)".into()),
            // 16 Dec (the user): a code block is a write: Always allow
            // writes covers it.
            AgentAccess::AskWrites if rules.always_writes => ok("nothing", Some(format!("{why}. It runs at once: the user always allows your writes here."))),
            // The write card, on every connection (Production too).
            AgentAccess::AskWrites => Verdict { needs: "approval", why: Some(format!("{why}. The run asks the user to Run it, or Esc.")), ..ok("", None) },
        };
    }
    match kind {
        CheckKind::Read | CheckKind::Command => ok("nothing", None),
        CheckKind::Transaction => ok(
            "nothing",
            rules.confirms_commits.then(|| "Your COMMIT or ROLLBACK ends a transaction of your own (your BEGIN, or a write that left it open); one holding the user's writes waits for their Commit bar: call wait_transaction".to_string()),
        ),
        CheckKind::Write | CheckKind::Ddl => {
            // A statement that commits by itself or takes effect at once
            // can't be rolled back: say so.
            // What PostgreSQL lets run inside the open transaction waits for
            // its COMMIT like any write.
            let in_txn = rules.gate.txn.is_some() || rules.gate.open.is_some();
            let waits = |what: &jnana_db::Irreversible| in_txn && matches!(what, jnana_db::Irreversible::Outside(_));
            let implicit = jnana_db::irreversible(sql, rules.engine).filter(|what| !waits(what)).map(|what| {
                let on = engine_name(rules.mark);
                match what {
                    jnana_db::Irreversible::Commits(verb) => match rules.gate.open {
                        Some((writes, uncounted)) => format!(
                            "{verb} commits by itself on {on} and can't be rolled back: it would commit the open transaction ({}) first",
                            jnana_db::gate::writes_words(writes, uncounted)
                        ),
                        None => format!("{verb} commits by itself on {on} and can't be rolled back"),
                    },
                    jnana_db::Irreversible::Alone(verb) | jnana_db::Irreversible::Outside(verb) => match rules.gate.open {
                        Some((writes, uncounted)) if jnana_db::gate::stops_server(&verb) => format!(
                            "{verb} stops the server on {on} and can't be rolled back: the open transaction ({}) is lost",
                            jnana_db::gate::writes_words(writes, uncounted)
                        ),
                        _ => format!("{verb} {} on {on} and can't be rolled back", jnana_db::gate::at_once_words(&verb)),
                    },
                }
            });
            // Only a statement that commits says nothing of running at once
            // while a transaction is open: it takes that one with it.
            let takes_it = matches!(jnana_db::irreversible(sql, rules.engine), Some(jnana_db::Irreversible::Commits(_)));
            let v = match rules.access {
                AgentAccess::ReadOnly => refuse(Code::ReadOnly, "this connection is read only: your writes are refused here (ask_to_run only if you want the user to run it)".into()),
                // The user's Always allow: no card (Jnana's own questions
                // still ask, below).
                AgentAccess::AskWrites if rules.always_writes => ok(
                    "nothing",
                    Some(match implicit {
                        Some(i) if takes_it && rules.gate.open.is_some() => format!("{i}."),
                        Some(i) => format!("{i}. It runs at once: the user always allows your writes here."),
                        None => "It runs at once, without asking: the user always allows your writes here.".into(),
                    }),
                ),
                // The same card everywhere, Production too (16 Dec).
                AgentAccess::AskWrites => Verdict {
                    needs: "approval",
                    why: Some(match implicit {
                        Some(i) => format!("{i}. It waits for the user's Allow."),
                        None => "It waits for the user's Allow.".into(),
                    }),
                    ..ok("", None)
                },
            };
            // Jnana's own questions (no WHERE, TRUNCATE, one that commits
            // by itself) never apply to an agent's statement, in a terminal
            // or a file (the user): the write card or Always allow decides.
            v
        }
    }
}

/// What `stmt` is when it is procedural code that may write whatever its
/// statements say: an anonymous PL/SQL block (Oracle BEGIN / DECLARE), a PostgreSQL
/// DO block, or a procedure call (CALL anywhere, EXEC / EXECUTE on
/// Oracle). `None` for anything else (BEGIN starts a transaction on
/// PostgreSQL and MySQL).
pub(super) fn procedural_kind(stmt: &str, engine: Engine) -> Option<&'static str> {
    let first = stmt
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with("--"))?
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .next()?
        .to_ascii_uppercase();
    match (first.as_str(), engine) {
        ("BEGIN" | "DECLARE", Engine::Oracle) => Some("A PL/SQL block"),
        ("DO", Engine::Postgres) => Some("A DO block"),
        ("CALL", _) | ("EXEC" | "EXECUTE", Engine::Oracle) => Some("A procedure call"),
        _ => None,
    }
}

/// Whether `stmt` gives a value as the empty string literal `''` (after
/// `=`, `,` or `(`, before `,`, `)`, `;`, a space or the end), not a quote
/// doubled inside a longer string ('it''s').
fn sets_empty_string(stmt: &str) -> bool {
    let b = stmt.as_bytes();
    let mut in_string = false;
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\'' {
            if !in_string && b.get(i + 1) == Some(&b'\'') {
                let before = stmt[..i].trim_end().chars().last();
                let after = stmt[i + 2..].chars().next();
                if matches!(before, Some('=' | ',' | '(')) && after.is_none_or(|c| c.is_whitespace() || matches!(c, ',' | ')' | ';')) {
                    return true;
                }
                i += 2;
                continue;
            }
            // Inside a string, '' is a quote: skip it.
            if in_string && b.get(i + 1) == Some(&b'\'') {
                i += 2;
                continue;
            }
            in_string = !in_string;
        }
        i += 1;
    }
    false
}

/// check's note on Oracle's LIMIT, which Jnana rewrites before sending.
const ORACLE_LIMIT_NOTE: &str = "Oracle has no LIMIT: Jnana runs it as FETCH FIRST n ROWS ONLY (OFFSET m ROWS FETCH NEXT n ROWS ONLY with an offset); the block says ran_as.";

/// Whether `stmt` has a LIMIT word outside strings and comments.
fn has_limit(stmt: &str) -> bool {
    use jnana_db::sql::{LexRules, TokenKind, lex};
    lex(stmt, LexRules::hint(stmt))
        .iter()
        .any(|t| matches!(t.kind, TokenKind::Keyword | TokenKind::Ident) && stmt[t.start..t.end].eq_ignore_ascii_case("LIMIT"))
}

/// The server's name as the user knows it: MariaDB when a connect said so.
fn engine_name(mark: jnana_db::EngineMark) -> &'static str {
    jnana_ui::engine_mark_label(mark)
}

/// The verdicts of every statement of `sql`, with 14c's names (null for a
/// statement that takes none, like SET).
pub fn check_sql(args: &Value, sql: &str, rules: Rules) -> Result<Vec<Value>, AgentError> {
    let named = super::names::fill(args, sql, rules.engine)?;
    let nameable = super::names::nameable(sql, rules.engine);
    // Each statement is judged with the transaction the ones before it leave.
    let mut rules = rules;
    Ok(jnana_db::sql::split_with_ranges_in(sql, rules.engine, rules.gate.settings)
        .into_iter()
        .map(|r| {
            let stmt = sql.get(r.clone()).unwrap_or_default().trim();
            let v = verdict(stmt, rules);
            let before = rules.gate.open.or(rules.gate.txn.map(|_| (0, false)));
            rules.gate.open = jnana_db::gate::open_after(before, stmt, rules.engine, rules.confirms_commits);
            if rules.gate.open.is_none() {
                rules.gate.txn = None;
            }
            let name = nameable.iter().position(|n| *n == r).and_then(|i| named.get(i));
            let mut out = json!({
                "sql": stmt,
                "kind": v.kind.as_str(),
                "allowed": v.allowed,
                "needs": v.needs,
                "name": name.map(|(n, _)| n.clone()),
                "named_by": name.map(|(_, by)| by.word()),
            });
            if let Some(why) = v.why {
                out["why"] = json!(why);
            }
            if let Some(code) = v.code {
                out["code"] = json!(code.word());
            }
            if rules.engine == Engine::Oracle && v.kind == CheckKind::Write && sets_empty_string(stmt) {
                out["note"] = json!("On Oracle '' is NULL: this sets NULL, not an empty string (and fails on a NOT NULL column).");
            }
            if rules.engine == Engine::Oracle && has_limit(stmt) {
                out["note"] = json!(ORACLE_LIMIT_NOTE);
            }
            out
        })
        .collect())
}

/// The rules of the connection `args` names (`connection`), or of the
/// terminal it names (`terminal`, default: the latest one).
pub(super) fn rules_of(client: ClientId, args: &Value, t: &Target, cx: &mut gpui_kit::AsyncApp) -> Result<Rules, AgentError> {
    let profile = match str_arg(args, "connection") {
        Some(arg) => {
            let arg = arg.to_string();
            cx.update(|cx| resolve_connection(&arg, cx))?.0
        }
        None => {
            let tab = readable_terminal(client, args, t, cx)?;
            cx.update(|cx| {
                let connection = tab.read(cx).connection();
                jnana_connections::ConnectionRegistry::global(cx).read(cx).profile(connection).cloned()
            })
            .ok_or_else(|| err(Code::NoAccess, "that terminal's connection is gone"))?
        }
    };
    let access = super::access::access_of(&profile);
    let always_writes = cx.update(|cx| {
        let agent = super::Hub::global(cx).read(cx).client_name(client).unwrap_or_default();
        jnana_ui::AppPrefs::global(cx).prefs().agents.allowed(&agent, jnana_db::AllowKind::Writes).is_some()
    });
    // The transaction open where the agent would run it: the terminal
    // named, else the agent's latest terminal on that connection.
    let tab = match str_arg(args, "terminal") {
        Some(_) => readable_terminal(client, args, t, cx).ok(),
        None => cx.update(|cx| super::Hub::global(cx).read(cx).session_terminals_on(client, profile.id, cx).last().cloned()),
    };
    let gate = tab
        .as_ref()
        .and_then(|tab| {
            cx.update(|cx| {
                let key = tab.read(cx).session_key()?;
                let registry = jnana_connections::ConnectionRegistry::global(cx).read(cx);
                let snap = registry.snapshot(key)?;
                Some(jnana_db::gate::GateState {
                    epoch: snap.epoch,
                    txn: snap.txn.as_ref().map(|t| t.id),
                    open: snap.txn.as_ref().map(|t| (t.writes.len(), t.uncounted())),
                    settings: None,
                })
            })
        })
        .unwrap_or_else(|| jnana_db::gate::GateState::idle(jnana_db::Epoch::FIRST));
    // Judged as the run will judge it: by the settings of the terminal's
    // session, else of the connection's.
    let settings = cx.update(|cx| {
        let registry = jnana_connections::ConnectionRegistry::global(cx).read(cx);
        let own = tab.as_ref().and_then(|tab| tab.read(cx).session_key());
        registry.server_settings(profile.id, own)
    });
    let gate = jnana_db::gate::GateState { settings, ..gate };
    Ok(Rules {
        engine: profile.engine,
        mark: profile.mark(),
        access,
        always_writes,
        production: profile.environment == Some(Environment::Production),
        confirms_commits: profile.confirms_commits(),
        gate,
    })
}

/// A statement that reads by its words and calls what can't be proven to
/// only read is no "nothing": judged as its run will judge it, in the same
/// words (`jnana_db::unproven`).
async fn unproven(statements: &mut [Value], rules: Rules, client: ClientId, args: &Value, t: &Target, cx: &mut gpui_kit::AsyncApp) -> Result<(), AgentError> {
    let reads: Vec<String> = statements
        .iter()
        .filter(|s| s["allowed"] == json!(true) && s["kind"] == json!("read"))
        .filter_map(|s| s["sql"].as_str().map(str::to_string))
        .collect();
    if reads.is_empty() {
        return Ok(());
    }
    let (connection, schema) = match str_arg(args, "connection") {
        Some(arg) => {
            let arg = arg.to_string();
            let id = cx.update(|cx| resolve_connection(&arg, cx))?.0.id;
            (cx.update(|cx| jnana_connections::ConnectionRegistry::global(cx).read(cx).connection(id)), None)
        }
        None => {
            let tab = readable_terminal(client, args, t, cx)?;
            cx.update(|cx| {
                let tab = tab.read(cx);
                let connection = jnana_connections::ConnectionRegistry::global(cx).read(cx).connection(tab.connection());
                (connection, tab.session().and_then(|s| s.current_schema()))
            })
        }
    };
    let found: Vec<(String, String)> = match connection {
        Some(connection) => jnana_ui::on_tokio(cx, async move { connection.unproven_writes(&reads, schema.as_deref()).await })
            .await
            .into_iter()
            .map(|hidden| (hidden.statement, hidden.why))
            .collect(),
        // Nothing to ask the server yet: what the words alone decide, and a
        // note where only the server knows.
        None => {
            if rules.engine != Engine::MySql {
                for s in statements.iter_mut().filter(|s| s["kind"] == json!("read") && s["sql"].as_str().is_some_and(|sql| sql.contains('('))) {
                    s["note"] = json!("Not connected yet: if it calls a function of the database's own users, running it may ask or refuse.");
                }
            }
            reads
                .iter()
                .filter_map(|sql| match jnana_db::unproven::judge(sql, rules.engine, "", &[]) {
                    jnana_db::unproven::Judgement::Write(why) => Some((sql.clone(), why)),
                    _ => None,
                })
                .collect()
        }
    };
    for s in statements.iter_mut() {
        let Some((_, why)) = found.iter().find(|(sql, _)| s["sql"].as_str() == Some(sql)) else { continue };
        match rules.access {
            AgentAccess::ReadOnly => {
                s["allowed"] = json!(false);
                s["needs"] = json!("ask_to_run");
                s["code"] = json!(Code::ReadOnly.word());
                s["why"] = json!(format!("this connection is read only: your writes are refused here (ask_to_run only if you want the user to run it). {why}"));
            }
            AgentAccess::AskWrites if rules.always_writes => {
                s["why"] = json!(format!("{why} It runs at once: the user always allows your writes here."));
            }
            AgentAccess::AskWrites => {
                s["needs"] = json!("approval");
                s["why"] = json!(format!("{why} It waits for the user's Allow."));
            }
        }
    }
    Ok(())
}

async fn check(client: ClientId, args: &Value, t: &Target, cx: &mut gpui_kit::AsyncApp) -> Res {
    let sql = args.get("sql").and_then(Value::as_str).filter(|s| !s.trim().is_empty()).ok_or_else(|| bad_args("sql", "\"sql\" is required"))?.to_string();
    // As statements of a file (run_file): that file's connection.
    let in_file = args.get("file").is_some_and(|f| !f.is_null());
    let mut args = args.clone();
    if in_file && str_arg(&args, "connection").is_none() {
        let file = super::file_tools::readable_file(client, &args, t, cx)?;
        let connection = cx.update(|cx| file.read(cx).connection(cx)).ok_or_else(|| err(Code::NoAccess, "that file has no connection"))?;
        args["connection"] = json!(connection.to_string());
    }
    let rules = rules_of(client, &args, t, cx)?;
    let mut statements = check_sql(&args, &sql, rules)?;
    unproven(&mut statements, rules, client, &args, t, cx).await?;
    if in_file {
        for s in &mut statements {
            // Under Always allow writes a file's writes run as any write.
            if !rules.always_writes {
                in_file_verdict(s);
            }
        }
    }
    Ok(json!({ "statements": statements, "access": rules.access.word(), "production": rules.production, "confirms_commits": rules.confirms_commits }))
}

/// A statement's verdict when run_file runs it: a write that is allowed
/// waits for the user's Run it on the approval card in the agent's
/// terminal (the same card on Production). Reads and refusals stay as
/// they are.
fn in_file_verdict(s: &mut Value) {
    let writes = matches!(s["kind"].as_str(), Some("write" | "ddl"));
    if !writes || s["allowed"] != json!(true) {
        return;
    }
    s["needs"] = json!("approval");
    s["why"] = json!("a write from a file: run_file asks the user to Run it (or Esc) on the approval card in your terminal on this connection");
}

/// `batch`'s look ahead (14h): the run steps' statements that would be
/// refused, as `{step, sql, why}`. A step whose own arguments are wrong is
/// left to fail when it runs.
pub(super) async fn refused_steps(client: ClientId, steps: &[Value], t: &Target, cx: &mut gpui_kit::AsyncApp) -> Vec<Value> {
    let mut out = Vec::new();
    for (i, step) in steps.iter().enumerate() {
        if step.get("tool").and_then(Value::as_str) != Some("run") {
            continue;
        }
        let args = step.get("args").cloned().unwrap_or_else(|| json!({}));
        let Some(sql) = args.get("sql").and_then(Value::as_str) else { continue };
        let Ok(rules) = rules_of(client, &args, t, cx) else { continue };
        let Ok(mut statements) = check_sql(&args, sql, rules) else { continue };
        // The run's own judgement, so a step it would refuse is refused now.
        if unproven(&mut statements, rules, client, &args, t, cx).await.is_err() {
            continue;
        }
        for s in statements.into_iter().filter(|s| s["allowed"] == json!(false)) {
            out.push(json!({ "step": i, "sql": s["sql"], "code": s["code"], "why": s["why"] }));
        }
    }
    out
}

/// The refusal of a whole batch, before anything ran.
pub(super) fn batch_refusal(refused: &[Value]) -> AgentError {
    let first_code = refused.first().and_then(|r| r["code"].as_str()).and_then(Code::from_word).unwrap_or(Code::ReadOnly);
    let lines: Vec<String> = refused
        .iter()
        .map(|r| format!("step {}: {} ({})", r["step"], r["sql"].as_str().unwrap_or(""), r["why"].as_str().unwrap_or("not allowed")))
        .collect();
    err(first_code, format!("Nothing ran: {} would be refused. {}", if refused.len() == 1 { "1 statement" } else { "some statements" }, lines.join("; ")))
        .hint("fix or drop those steps, or pass stop_on_error: false to run the rest (a write on a read-only connection can't run as yours; ask_to_run only if you want the user to run it)")
}

/// The schema `tools/list` gives.
pub fn tool_list() -> Vec<Value> {
    vec![json!({
        "name": "check",
        "description": "Says what each statement of sql would need before it runs, without running anything: kind (read, write, ddl, command, transaction), allowed, needs (nothing: it runs at once in your terminal; approval: the user's Allow on the write card (every write, on every connection, Production too, unless the user always allows your writes; PL/SQL, DO blocks and procedure calls are writes too); or ask_to_run: the connection is read only, so you can't write there. Jnana's own safety questions (no WHERE, TRUNCATE, a statement that commits by itself) never ask about your statements, in your terminal or a file: the write card or Always allow writes decides), the name it would get (name, named_by) and why. Use it before a run or a batch to plan around approvals and refusals. Give connection (name or id) or terminal (default: your latest). With file, it checks them as run_file would run them there: every write in a file needs approval (the user's Allow on the card in your terminal).",
        "inputSchema": { "type": "object", "properties": {
            "sql": { "type": "string" },
            "connection": { "type": "string", "description": "A connection's name or id from list_connections." },
            "terminal": { "type": ["integer", "string"], "description": "A terminal (its handle like t1, id or title); its connection's rules apply. Default: your latest." },
            "file": { "type": ["integer", "string"], "description": "A file tab (handle like f1, id, path or title): check the statements as run_file would run them there." },
            "name": super::names::schema(),
        }, "required": ["sql"] },
    })]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A write in a file needs approval, under Always allow too, and the
    /// same on Production (16 Dec: no typed name).
    #[test]
    fn a_file_s_writes_need_approval() {
        let mut w = json!({ "kind": "write", "allowed": true, "needs": "nothing" });
        in_file_verdict(&mut w);
        assert_eq!(w["needs"], "approval");
        assert!(w["why"].as_str().unwrap().starts_with("a write from a file"));
        let mut ddl = json!({ "kind": "ddl", "allowed": true, "needs": "nothing" });
        in_file_verdict(&mut ddl);
        assert_eq!(ddl["needs"], "approval");
        let mut read = json!({ "kind": "read", "allowed": true, "needs": "nothing" });
        in_file_verdict(&mut read);
        assert_eq!(read["needs"], "nothing", "reads run as they are");
        let mut refused = json!({ "kind": "write", "allowed": false, "needs": "ask_to_run" });
        in_file_verdict(&mut refused);
        assert_eq!(refused["needs"], "ask_to_run", "read only still refuses");
    }

    fn rules(access: AgentAccess, production: bool, confirms_commits: bool) -> Rules {
        Rules { engine: Engine::Postgres, mark: jnana_db::EngineMark::Postgres, access, always_writes: false, production, confirms_commits, gate: idle() }
    }

    /// The user always allows the agent's writes here.
    fn always(production: bool, confirms_commits: bool) -> Rules {
        Rules { always_writes: true, ..rules(AgentAccess::AskWrites, production, confirms_commits) }
    }

    /// No transaction open.
    fn idle() -> jnana_db::gate::GateState {
        jnana_db::gate::GateState::idle(jnana_db::Epoch::FIRST)
    }

    /// A transaction open with `writes` (`uncounted`: more the parser
    /// couldn't count).
    fn open(writes: usize, uncounted: bool) -> jnana_db::gate::GateState {
        jnana_db::gate::GateState {
            epoch: jnana_db::Epoch::FIRST,
            txn: Some(jnana_db::TxnId::for_test(1)),
            open: Some((writes, uncounted)),
            settings: None,
        }
    }

    #[test]
    fn reads_need_nothing_anywhere() {
        for r in [rules(AgentAccess::ReadOnly, false, false), rules(AgentAccess::AskWrites, false, false), always(false, false)] {
            for production in [false, true] {
                let v = verdict("select * from orders", Rules { production, ..r });
                assert_eq!((v.kind, v.allowed, v.needs), (CheckKind::Read, true, "nothing"), "{r:?} {production}");
            }
        }
    }

    /// 16 Dec (the user): the same on every connection. A write asks with
    /// the card, Production too (no typed name); Always allow runs it,
    /// Production too; read only refuses.
    #[test]
    fn writes_ask_the_same_everywhere() {
        let update = "update orders set status = 'x' where id = 1";
        let ro = verdict(update, rules(AgentAccess::ReadOnly, false, false));
        assert_eq!((ro.allowed, ro.needs, ro.code), (false, "ask_to_run", Some(Code::ReadOnly)));
        for production in [false, true] {
            let ask = verdict(update, rules(AgentAccess::AskWrites, production, false));
            assert_eq!((ask.allowed, ask.needs), (true, "approval"), "Production {production}");
            let rw = verdict(update, always(production, false));
            assert_eq!((rw.allowed, rw.needs), (true, "nothing"), "Production {production}");
            let why = rw.why.unwrap();
            assert!(why.contains("without asking"), "{why}");
        }
    }

    #[test]
    fn unknown_statements_count_as_writes() {
        let v = verdict("frobnicate the orders", rules(AgentAccess::ReadOnly, false, false));
        assert_eq!((v.kind, v.allowed), (CheckKind::Write, false));
    }

    #[test]
    fn ddl_that_commits_says_so() {
        let v = verdict("create table t (id int)", Rules { engine: Engine::Oracle, mark: jnana_db::EngineMark::Oracle, ..always(false, false) });
        assert_eq!(v.kind, CheckKind::Ddl);
        let why = v.why.unwrap();
        assert!(why.contains("commits by itself on Oracle and can't be rolled back"), "{why}");
    }

    /// An UPDATE is uncommitted and the agent checks an ALTER TABLE: Jnana's
    /// question never applies to an agent's statement (terminal or file),
    /// so it never needs confirm; never "runs at once" while a transaction
    /// is open.
    #[test]
    fn ddl_with_a_transaction_open_would_commit_it_first() {
        let oracle = |gate| Rules { engine: Engine::Oracle, mark: jnana_db::EngineMark::Oracle, gate, ..always(false, false) };
        let sql = "alter table orders add note varchar2(20)";
        let v = verdict(sql, oracle(open(1, false)));
        assert_eq!(v.needs, "nothing");
        assert!(!v.why.unwrap().contains("runs at once"));
        let none = verdict(sql, oracle(idle()));
        assert_eq!(none.needs, "nothing", "no transaction open: unchanged");
        assert!(none.why.unwrap().contains("runs at once"));
        // A plain write in the open transaction doesn't commit it.
        assert_eq!(verdict("update orders set note = 'x' where id = 1", oracle(open(1, false))).needs, "nothing");
    }

    /// A script's own COMMIT or BEGIN is followed: what comes after is judged
    /// with the transaction it leaves.
    #[test]
    fn a_script_s_transaction_is_followed() {
        let open_rules = Rules { gate: open(1, false), ..always(false, true) };
        let out = check_sql(&json!({}), "COMMIT; VACUUM orders;", open_rules).unwrap();
        assert_eq!(out[1]["allowed"], json!(true), "{out:?}");
        let out = check_sql(&json!({}), "BEGIN; VACUUM orders;", always(false, true)).unwrap();
        assert_eq!(out[1]["allowed"], json!(false), "{out:?}");
    }

    /// What takes effect at once is never said to wait for a COMMIT.
    #[test]
    fn what_takes_effect_at_once_is_said_so() {
        let mysql = |rules: Rules| Rules { engine: Engine::MySql, mark: jnana_db::EngineMark::MySql, ..rules };
        for (sql, rules) in [
            ("PURGE BINARY LOGS BEFORE NOW()", mysql(rules(AgentAccess::AskWrites, false, true))),
            ("SET GLOBAL read_only = 1", mysql(always(false, true))),
            ("KILL 7", mysql(Rules { gate: open(1, false), ..rules(AgentAccess::AskWrites, false, true) })),
            ("VACUUM t", rules(AgentAccess::AskWrites, false, true)),
        ] {
            let why = verdict(sql, rules).why.expect(sql);
            assert!(why.contains("takes effect at once") && why.contains("can't be rolled back"), "{sql}: {why}");
            assert!(!why.contains("COMMIT"), "{sql}: {why}");
        }
        // SHUTDOWN loses the open write.
        let why = verdict("SHUTDOWN", mysql(Rules { gate: open(1, false), ..rules(AgentAccess::AskWrites, false, true) })).why.expect("why");
        assert!(why.contains("SHUTDOWN stops the server on MySQL") && why.contains("the open transaction (1 write) is lost"), "{why}");
    }

    /// A PL/SQL block, DO block or procedure call is a write (16 Dec): the
    /// card asks, and Always allow writes covers it.
    #[test]
    fn procedural_code_is_a_write_for_the_card() {
        let ora = |access| Rules { engine: Engine::Oracle, mark: jnana_db::EngineMark::Oracle, ..rules(access, false, false) };
        let block = "BEGIN\n  UPDATE orders SET note = 'x' WHERE id = 1;\n  COMMIT;\nEND;\n/";
        let always = verdict(block, Rules { always_writes: true, ..ora(AgentAccess::AskWrites) });
        assert_eq!((always.allowed, always.needs), (true, "nothing"), "Always allow writes covers a code block");
        let v = verdict(block, ora(AgentAccess::AskWrites));
        let why = v.why.unwrap();
        assert!(why.starts_with("A PL/SQL block may write or commit inside it, whatever its statements say."), "{why}");
        assert!(why.contains("The run asks the user to Run it, or Esc"), "{why}");
        assert_eq!(verdict(block, ora(AgentAccess::AskWrites)).needs, "approval");
        assert_eq!(verdict(block, Rules { production: true, ..ora(AgentAccess::AskWrites) }).needs, "approval", "the same card on Production");
        assert!(!verdict(block, ora(AgentAccess::ReadOnly)).allowed);
        assert_eq!(procedural_kind("-- jnana: Fix notes\nDECLARE n NUMBER; BEGIN NULL; END;", Engine::Oracle), Some("A PL/SQL block"));
        assert_eq!(procedural_kind("exec refresh_stats", Engine::Oracle), Some("A procedure call"));
        assert_eq!(procedural_kind("CALL archive_orders(2024)", Engine::MySql), Some("A procedure call"));
        assert_eq!(procedural_kind("call archive_orders(2024)", Engine::Postgres), Some("A procedure call"));
        assert_eq!(procedural_kind("DO $$ BEGIN PERFORM 1; END $$", Engine::Postgres), Some("A DO block"));
        // BEGIN starts a transaction on PostgreSQL and MySQL.
        assert_eq!(procedural_kind("begin", Engine::Postgres), None);
        assert_eq!(procedural_kind("BEGIN;", Engine::MySql), None);
        assert_eq!(procedural_kind("update orders set note = 'x' where id = 1", Engine::Oracle), None);
        assert_eq!(procedural_kind("EXECUTE stmt_1", Engine::Postgres), None, "a prepared statement");
    }

    /// Oracle reads '' as NULL: a write that sets one says so.
    #[test]
    fn an_empty_string_on_oracle_is_noted_as_null() {
        assert!(sets_empty_string("update orders set note = '' where id = 1"));
        assert!(sets_empty_string("insert into t (a, b) values (1, '')"));
        assert!(sets_empty_string("insert into t values ('', 2)"));
        assert!(!sets_empty_string("update t set note = 'it''s' where id = 1"), "a doubled quote inside a string");
        assert!(!sets_empty_string("update t set note = 'x' where id = 1"));
        assert!(!sets_empty_string("update t set note = '''' where id = 1"), "a string holding one quote");
    }

    #[test]
    fn confirm_commits_shapes_transactions() {
        let commit = verdict("commit", always(false, true));
        assert_eq!((commit.kind, commit.allowed), (CheckKind::Transaction, true));
        assert!(commit.why.unwrap().contains("wait_transaction"));
        // VACUUM takes effect at once: said on the card, refused only while
        // a transaction is open.
        let vacuum = verdict("vacuum orders", rules(AgentAccess::AskWrites, false, true));
        assert_eq!((vacuum.allowed, vacuum.needs), (true, "approval"));
        assert!(vacuum.why.unwrap().contains("VACUUM takes effect at once on PostgreSQL and can't be rolled back"));
        let open = jnana_db::gate::GateState { txn: Some(jnana_db::TxnId::for_test(1)), ..idle() };
        let inside = verdict("vacuum orders", Rules { gate: open, ..always(false, true) });
        assert_eq!((inside.allowed, inside.code), (false, Some(Code::TransactionOpen)));
    }

    #[test]
    fn every_statement_gets_its_verdict_and_name() {
        let sql = "set search_path to shop; select * from orders; update orders set status = 'x' where id = 1";
        let out = check_sql(&json!({ "name": ["Open orders"] }), sql, rules(AgentAccess::AskWrites, false, false)).unwrap();
        assert_eq!(out.len(), 3);
        assert_eq!(out[0]["kind"], "command");
        assert_eq!(out[0]["name"], Value::Null, "SET takes no name");
        assert_eq!((out[1]["name"].as_str(), out[1]["named_by"].as_str()), (Some("Open orders"), Some("agent")));
        assert_eq!(out[2]["needs"], "approval");
        assert_eq!(out[2]["named_by"], "jnana");
        let extra = check_sql(&json!({ "name": ["a", "b", "c"] }), "select 1", always(false, false)).unwrap_err();
        assert_eq!(extra.code, Code::NamesExtra);
    }

    #[test]
    fn a_batch_refusal_lists_the_steps() {
        let e = batch_refusal(&[json!({ "step": 1, "sql": "delete from t", "code": "read_only", "why": "read only" })]);
        assert_eq!(e.code, Code::ReadOnly);
        assert!(e.message.contains("step 1: delete from t (read only)"), "{}", e.message);
        assert!(e.hint.unwrap().contains("stop_on_error: false"));
    }

    #[test]
    fn a_write_with_no_where_needs_the_users_confirm() {
        for sql in ["delete from orders", "update orders set status = 'x'"] {
            // No question for an agent's statement, terminal or file.
            let v = verdict(sql, always(false, false));
            assert_eq!((v.allowed, v.needs), (true, "nothing"), "{sql}");
        }
        // Ask writes: the approval already asks; it stays approval.
        assert_eq!(verdict("delete from orders", rules(AgentAccess::AskWrites, false, false)).needs, "approval");
        assert_eq!(verdict("delete from orders where id = 1", always(false, false)).needs, "nothing");
    }

    /// TRUNCATE empties the table: the run asks Run anyway (as for a
    /// DELETE without WHERE), in its own words.
    #[test]
    fn truncate_needs_the_users_confirm_in_its_own_words() {
        // PostgreSQL: transactional, so undoable until COMMIT.
        assert_eq!(verdict("truncate table orders", always(false, false)).needs, "nothing", "Jnana's question never asks an agent");
        // MySQL, MariaDB and Oracle: it commits by itself; still no question.
        for (engine, mark) in [(Engine::MySql, jnana_db::EngineMark::MySql), (Engine::MySql, jnana_db::EngineMark::MariaDb), (Engine::Oracle, jnana_db::EngineMark::Oracle)] {
            let r = Rules { engine, mark, ..always(false, false) };
            let v = verdict("truncate table orders", r);
            assert_eq!(v.needs, "nothing", "{engine:?}");
        }
    }

    /// TRUNCATE on MariaDB commits by itself: said so, the server named as
    /// MariaDB, and Confirm commits makes it need confirm.
    #[test]
    fn a_statement_that_commits_by_itself_says_so() {
        let maria = |always_writes, confirms_commits| Rules { engine: Engine::MySql, mark: jnana_db::EngineMark::MariaDb, always_writes, ..rules(AgentAccess::AskWrites, false, confirms_commits) };
        for sql in ["truncate table orders", "alter table orders add column note text"] {
            let v = verdict(sql, maria(true, false));
            let why = v.why.clone().unwrap();
            assert!(why.contains("commits by itself on MariaDB and can't be rolled back"), "{sql}: {why}");
            assert!(!why.contains("MySQL"), "{sql}: {why}");
            assert_eq!(verdict(sql, maria(true, true)).needs, "nothing", "{sql}: the agent's terminal never asks Run anyway (16 Dec)");
            let ask = verdict(sql, maria(false, false));
            assert_eq!(ask.needs, "approval");
            assert!(ask.why.unwrap().contains("It waits for the user's Allow."), "{sql}");
        }
    }

    /// check says Oracle runs LIMIT as FETCH FIRST; a 'limit' in a string
    /// or comment doesn't count.
    #[test]
    fn oracle_limit_is_noted() {
        assert!(super::has_limit("SELECT * FROM t LIMIT 10"));
        assert!(!super::has_limit("SELECT 'limit' FROM t -- limit"));
        assert!(super::ORACLE_LIMIT_NOTE.contains("FETCH FIRST"));
    }
}
