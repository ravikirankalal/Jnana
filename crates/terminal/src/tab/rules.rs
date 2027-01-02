//! The tab's pure rules and texts: functions of plain values with no tab
//! state and no context, so each is tested on its own. Marks and times
//! folded from a statement's parts, who wrote in a transaction, the agent's
//! Autocommit mode and its refusal, the scroll-follow test, spool and
//! "Ran as" text, and the wording of the gate's and the connection's
//! sentences.
//!
//! Not here: anything that reads or changes the tab (`tab.rs` and its other
//! children). A rule that needs `self` or a `cx` belongs next to the method
//! that uses it, not in this file.

use super::*;

/// A block's name: its one named statement's; none when it holds several.
pub(super) fn block_name(queued: &VecDeque<Queued>) -> Option<BlockName> {
    let mut named = queued.iter().filter_map(|q| q.name.clone());
    let first = named.next()?;
    named.next().is_none().then_some(first)
}

/// Colour results as Preferences › Terminal sets it for `engine`.
pub(super) fn colour_default(engine: Engine, cx: &App) -> bool {
    jnana_ui::AppPrefs::global(cx).prefs().terminal.for_engine(engine).colour_results
}

pub(super) fn placeholder(engine: Engine) -> &'static str {
    match engine {
        Engine::Postgres => "Type SQL, or \\? for commands",
        Engine::MySql => "Type SQL, or help for commands",
        Engine::Oracle => "Type SQL, or HELP for commands",
    }
}

pub(super) fn plural(n: usize, one: &'static str, many: &'static str) -> &'static str {
    if n == 1 { one } else { many }
}

/// A statement's mark and next step once its further parts (mysql's
/// further result sets, the rest of a delimited group) are in: the worst
/// mark of all, and the next step of the first part that failed (the
/// statement's own when it failed itself).
pub(super) fn fold_parts<E>(mark: Mark, on_error: E, parts: impl IntoIterator<Item = (Mark, E)>) -> (Mark, E) {
    let (mut mark, mut on_error) = (mark, on_error);
    let mut failed = mark == Mark::Error;
    for (part_mark, part_on_error) in parts {
        if part_mark == Mark::Error && !failed {
            failed = true;
            on_error = part_on_error;
        }
        mark = worse(mark, part_mark);
    }
    (mark, on_error)
}

/// The server's time for a statement and the parts it returned
/// (`take_more_results`), each statement counted once: a CALL's further
/// result sets repeat its own time, a group's next statements bring theirs.
pub(super) fn server_time<'a>(results: impl IntoIterator<Item = (&'a str, Duration)>) -> Duration {
    let mut last: Option<&str> = None;
    let mut total = Duration::ZERO;
    for (sql, elapsed) in results {
        if last != Some(sql) {
            total += elapsed;
            last = Some(sql);
        }
    }
    total
}

pub(super) fn worse(a: Mark, b: Mark) -> Mark {
    let rank = |m: Mark| match m {
        Mark::Ok | Mark::Running => 0,
        Mark::Refused => 1,
        Mark::Error => 2,
        Mark::Cancelled => 3,
    };
    if rank(b) > rank(a) { b } else { a }
}

/// Whether `b` belongs to an agent's call of `step` (see
/// [`TerminalTab::call_blocks_since`]).
pub(super) fn call_block(b: &Block, step: Option<u32>) -> bool {
    match b.by() {
        block::RunBy::You => false,
        block::RunBy::Jnana => true,
        block::RunBy::Agent | block::RunBy::Assisted => step.is_none() || b.agent.as_ref().is_some_and(|a| a.step == step),
    }
}

pub(super) fn is_production(p: &jnana_db::ConnectionProfile) -> bool {
    p.environment == Some(jnana_db::Environment::Production)
}

/// The gate question's last line while it waits; it goes once answered.
pub(super) const RUN_ANYWAY_HINT: &str = "Run anyway, or Esc to leave it.";
/// The question's buttons, as drawn (view.rs) and named to agents.
pub(crate) const CONFIRM_RUN: &str = "Run anyway";
pub(crate) const CONFIRM_CANCEL: &str = "Cancel";

/// A statement that opens a transaction on purpose.
pub(super) fn begins_txn(stmt: &str) -> bool {
    // A PL/SQL block ("BEGIN UPDATE …; END;") is not one: only BEGIN alone
    // or BEGIN WORK / TRANSACTION / ISOLATION ….
    let words: Vec<String> = stmt.split_whitespace().take(2).map(|w| w.trim_end_matches(';').to_ascii_uppercase()).collect();
    match (words.first().map(String::as_str), words.get(1).map(String::as_str)) {
        (Some("BEGIN"), None | Some("" | "WORK" | "TRANSACTION" | "ISOLATION" | "READ")) => true,
        (Some("START" | "SET"), Some("TRANSACTION")) => true,
        _ => false,
    }
}


/// Who wrote in `blocks`: (the agent, by name, and whether you did). A
/// block counts when one of its statements writes. A statement you ran from
/// the agent's ask (assisted) is yours.
pub(super) fn writers<'a>(blocks: impl Iterator<Item = &'a crate::Block>, engine: jnana_db::Engine) -> (Option<String>, bool) {
    let (mut agent, mut you) = (None, false);
    for b in blocks {
        if !b.statements.iter().any(|s| jnana_db::safety::is_write(s, engine)) {
            continue;
        }
        match b.run_by {
            block::RunBy::Agent => agent = agent.or_else(|| b.agent.as_ref().map(|a| a.name.clone())),
            block::RunBy::You | block::RunBy::Assisted => you = true,
            block::RunBy::Jnana => {}
        }
    }
    (agent, you)
}

/// Whether you ran a statement in one of `blocks`, whatever it says (one
/// from the agent's ask too; not a settings command of the sheet's).
pub(super) fn you_ran<'a>(mut blocks: impl Iterator<Item = &'a crate::Block>) -> bool {
    blocks.any(|b| matches!(b.run_by, block::RunBy::You | block::RunBy::Assisted) && !b.from_settings && !b.statements.is_empty())
}

/// The note on a joined end (canvas P12–P14): the agent's own "sent by
/// Qa19Bot · 16:31:00", the Commit bar's "your Commit · …" / "your Roll
/// back · …", else "typed by you · …".
pub(super) fn end_note(agent: Option<&str>, by_bar: Option<bool>, now: &str) -> String {
    match (agent, by_bar) {
        (Some(name), _) => format!("sent by {name} · {now}"),
        (None, Some(true)) => format!("your Commit · {now}"),
        (None, Some(false)) => format!("your Roll back · {now}"),
        (None, None) => format!("typed by you · {now}"),
    }
}

/// The name the Commit bar's waiting line gives `waiter`: the terminal's
/// own agent by its registered name (`display`) when `waiter` is its
/// client's (`client`), as the status bar says it.
pub(super) fn waiter_name(waiter: &str, client: Option<&str>, display: Option<&str>) -> String {
    match (client, display) {
        (Some(c), Some(d)) if c == waiter && !d.is_empty() => d.to_string(),
        _ => waiter.to_string(),
    }
}

/// [`TerminalTab::agent_own_txn`] over the blocks since the transaction
/// opened: an agent's ([`agent_opened`]) in which you have run nothing.
pub(super) fn agent_began<'a>(blocks: impl Iterator<Item = &'a crate::Block> + Clone, engine: jnana_db::Engine) -> Option<String> {
    if you_ran(blocks.clone()) {
        return None;
    }
    agent_opened(blocks, engine)
}

/// The agent whose transaction `blocks` opened: the first one that begins it
/// on purpose, or that wrote in it (every write waits for COMMIT), is its.
pub(super) fn agent_opened<'a>(blocks: impl Iterator<Item = &'a crate::Block>, engine: jnana_db::Engine) -> Option<String> {
    let begins = |b: &crate::Block| engine != jnana_db::Engine::Oracle && b.statements.iter().any(|s| begins_txn(s.trim()));
    let writes = |b: &crate::Block| b.run_by == block::RunBy::Agent && b.statements.iter().any(|s| jnana_db::safety::is_write(s, engine));
    let mut blocks = blocks.peekable();
    // MySQL, MariaDB: `blocks` starts where the server first said one is open,
    // whatever those words were (`SET @x = f()`): an agent's there is its.
    if engine == jnana_db::Engine::MySql
        && let Some(first) = blocks.peek()
        && first.run_by == block::RunBy::Agent
        && let Some(agent) = first.agent.as_ref()
    {
        return Some(agent.name.clone());
    }
    let opener = blocks.find(|b| begins(b) || writes(b))?;
    let agent = opener.agent.as_ref()?;
    (opener.run_by == block::RunBy::Agent).then(|| agent.name.clone())
}

/// Phase 18 (13): whether the view at `offset` (scrolled `-offset` from the
/// top, at most `max`) was within one `line` of the transcript's foot. A
/// transcript shorter than the view (`max` 0) is at its foot.
pub(super) use jnana_ui::system::follows;

/// What a finished block appends to the output file: with `echoes` (mysql
/// tee, SQL*Plus SPOOL) the prompt and input, then the output; without
/// (psql `\o`) the output alone, and nothing when it printed nothing.
pub(super) fn spool_text(prompt: &str, input: &str, output: &str, echoes: bool) -> Option<String> {
    if echoes {
        Some(format!("{prompt} {input}\n{output}"))
    } else {
        (!output.is_empty()).then(|| output.to_string())
    }
}

/// How many of a formatted result's first lines are substitution's "Ran
/// as: …" (`Console::format`): its first line and the continuation lines
/// it indents by eight spaces.
pub(super) fn ran_as_lines(lines: &[&str]) -> usize {
    match lines.first() {
        Some(first) if first.starts_with("Ran as: ") => 1 + lines[1..].iter().take_while(|l| l.starts_with("        ")).count(),
        _ => 0,
    }
}

/// [`TerminalTab::keychain_wait`]: only while the registry waits for the
/// keychain and the terminal shows a connecting state (no session yet, not
/// held for Connect).
pub(super) fn keychain_line(waits: bool, connected: bool, held: bool) -> Option<&'static str> {
    (waits && !connected && !held).then_some(jnana_connections::KEYCHAIN_WAIT)
}

/// The agent's name for the statement after the `ran` ones that ran (the
/// unterminated one), from the names it sent.
pub(super) fn unended_name(sent: &[String], ran: usize, agent: &str) -> Option<BlockName> {
    sent.get(ran).map(|s| s.trim()).filter(|s| !s.is_empty()).map(|s| BlockName::new(s, block::NameBy::Agent(agent.to_string())))
}

/// An agent's input that ends inside something: how its block's error starts.
pub const UNFINISHED_TEXT: &str = "Unfinished: the input ends inside ";

/// [`UNFINISHED_TEXT`] with what is open.
pub(super) fn unfinished_text(open: &str) -> String {
    format!("{UNFINISHED_TEXT}{open}, so the last statement didn’t run and nothing was kept.")
}

/// An agent's statement Jnana won't add the terminator to: how its block's
/// error starts.
pub const UNENDED_TEXT: &str = "Not ended: end it with ; yourself: ";

/// [`UNENDED_TEXT`] with why.
pub(super) fn unended_text(why: &str) -> String {
    format!("{UNENDED_TEXT}{why}. The last statement didn’t run and nothing was kept.")
}

/// An agent's input that ends without a terminator: the error its block
/// shows (the text stays in the buffer, as the client keeps it).
pub fn no_terminator_text(engine: Engine) -> String {
    let end = match engine {
        Engine::Oracle => "add ; at the end, or a line holding only / after a PL/SQL block",
        Engine::Postgres | Engine::MySql => "add ; at the end",
    };
    format!("No terminator: the last statement didn’t run and nothing was kept; {end}.")
}

/// The gate's line for a statement that commits by itself: db's question
/// while a transaction is open (it would commit those writes first), else
/// that it can't be rolled back.
pub(super) fn implicit_commit_text(verb: &str, engine: Engine, name: &str, open: Option<(usize, bool)>) -> String {
    jnana_db::gate::implicit_commit_question(verb, open).unwrap_or_else(|| {
        let takes = if jnana_db::gate::commits_when_run(verb, engine) { "commits at once" } else { jnana_db::gate::at_once_words(verb) };
        format!("{verb} {takes} on {name}; it can’t be rolled back.")
    })
}

pub(super) fn is_truncate(verb: &str) -> bool {
    verb.eq_ignore_ascii_case("TRUNCATE")
}

/// The gate's line for a write with no WHERE. TRUNCATE empties the table,
/// and only PostgreSQL can take it back (until COMMIT).
pub(super) fn unbounded_text(verb: &str, table: Option<&str>, engine: Engine) -> String {
    let table = table.unwrap_or("the table");
    if is_truncate(verb) {
        let undo = match engine {
            Engine::Postgres => "It can be undone until COMMIT.",
            Engine::MySql | Engine::Oracle => "It can’t be rolled back.",
        };
        format!("TRUNCATE empties {table}: every row goes. {undo}")
    } else {
        format!("{verb} has no WHERE: it changes every row of {table}.")
    }
}

/// Why a connect failed after `after`: `waiting` while the connection
/// itself was connecting, else the terminal's own connection; ends with how
/// to try again.
pub(super) fn connect_timeout_text(name: &str, waiting: bool, after: Duration) -> String {
    let s = after.as_secs();
    if waiting {
        format!("{name} didn’t connect within {s} s. To try again, focus the prompt or run it again.")
    } else {
        format!("the terminal’s own connection to {name} didn’t open within {s} s (no answer from the server). To try again, focus the prompt or run it again.")
    }
}

/// How [`not_connected_text`] starts: what tells a block stopped before its
/// statement was sent from one that ran.
pub const NOT_CONNECTED_STARTS: &str = "Not run: the terminal’s connection";

/// A run stopped while the terminal's connection hadn't opened: what it
/// says above "Cancelled." (`failed`: why the connect failed, if it did).
pub(super) fn not_connected_text(name: &str, failed: Option<&str>) -> String {
    match failed {
        Some(why) => format!("{NOT_CONNECTED_STARTS} to {name} didn’t open: {why}"),
        None => format!("{NOT_CONNECTED_STARTS} to {name} hadn’t opened yet."),
    }
}
