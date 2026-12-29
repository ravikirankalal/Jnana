//! The statement names (`-- jnana:` lines) in a file's text: who wrote each,
//! what the agent is told became of the names it sent, and the text
//! arithmetic that reads names, offsets and statement lines back from the
//! file as it is now.
//!
//! Not here: the name rules themselves (`crate::agents::names`), the edit
//! that applies them (`edit_file` in the parent `file_tools.rs`), or the
//! run's answer (`run_file.rs`).

use gpui_kit::{AppContext as _, AsyncApp, Entity};
use jnana_query::QueryTab;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::agents::errors::{AgentError, window_gone};
use crate::agents::{ClientId, Hub, Target};

/// How a file's text is cut into its numbered statements: by the engine, as
/// the file's session reads it.
#[derive(Debug, Clone, Copy)]
pub(super) struct Cut {
    pub engine: jnana_db::Engine,
    pub settings: Option<jnana_db::sql::ServerSettings>,
}

impl From<jnana_db::Engine> for Cut {
    fn from(engine: jnana_db::Engine) -> Self {
        Self { engine, settings: None }
    }
}

impl Cut {
    pub fn ranges(self, text: &str) -> Vec<std::ops::Range<usize>> {
        jnana_db::sql::split_with_ranges_in(text, self.engine, self.settings)
    }
}

/// Byte offset of the start of 1-based `line` in `text` (its end when the
/// text has fewer lines).
pub(super) fn line_offset(text: &str, line: usize) -> usize {
    text.split_inclusive('\n').take(line.saturating_sub(1)).map(str::len).sum()
}

/// The agent names the statements starting at `starts` (bytes in the
/// file's text now), last first so earlier offsets hold: each answer is
/// (name, what happened). Phase 23 (QA Run 23, defect 4): History records
/// each name's author as the agent is told it: the names in `jnana` (those
/// Jnana generated for statements the agent left unnamed) as Jnana's, the
/// rest as the agent's, by its registered name `agent`.
pub(super) fn name_statements(file: &Entity<QueryTab>, starts: &[(usize, String)], agent: &str, jnana: &[String], t: &Target, cx: &mut AsyncApp) -> Result<Vec<(String, &'static str)>, AgentError> {
    let mut out = Vec::with_capacity(starts.len());
    for (start, name) in starts.iter().rev() {
        let by = name_author(name, agent, jnana);
        let outcome = cx
            .update_window(t.window, |_, window, cx| file.update(cx, |f, cx| f.name_statement_by(*start, name, by, window, cx)))
            .map_err(window_gone)?;
        out.push((name.clone(), crate::agents::names::outcome_word(&outcome)));
    }
    out.reverse();
    Ok(out)
}

/// Who History records as the author of `name`: Jnana for a name it
/// generated (`jnana`), else the agent `agent` that gave it.
pub(super) fn name_author(name: &str, agent: &str, jnana: &[String]) -> jnana_db::history::NamedBy {
    if jnana.iter().any(|n| n == name) { jnana_db::history::NamedBy::Jnana } else { jnana_db::history::NamedBy::Agent(agent.to_string()) }
}

/// The names in a new file's `text` as `fill` gave them: (statement SQL,
/// name, who named it), for History. A name the agent wrote in its text
/// itself is the agent's.
pub(super) fn written_names(text: &str, filled: &[(String, crate::agents::names::NamedBy)], engine: jnana_db::Engine) -> Vec<(String, String, crate::agents::names::NamedBy)> {
    crate::agents::names::nameable(text, engine)
        .into_iter()
        .filter_map(|r| match jnana_db::names::above(text, r.start, engine).0 {
            jnana_db::names::Above::Jnana(name) => {
                let name = crate::agents::names::clean(&name);
                let by = filled.iter().find(|(n, _)| *n == name).map_or(crate::agents::names::NamedBy::Agent, |(_, by)| *by);
                Some((text.get(r).unwrap_or_default().to_string(), name, by))
            }
            _ => None,
        })
        .collect()
}

/// Records who wrote each of `names` (statement SQL, name, by) on
/// `connection`, by the agent's registered name: History then stores the
/// same author with every run of those statements as the agent was told.
pub(super) fn record_names(client: ClientId, connection: Uuid, engine: Option<jnana_db::Engine>, names: &[(String, String, crate::agents::names::NamedBy)], cx: &mut AsyncApp) {
    if names.is_empty() {
        return;
    }
    cx.update(|cx| {
        let Some(history) = jnana_connections::StatementLog::global(cx).read(cx).history() else { return };
        let agent = Hub::global(cx).read(cx).agent_label(client).unwrap_or_default();
        for (sql, name, by) in names {
            let by = match by {
                crate::agents::names::NamedBy::Agent => jnana_db::history::NamedBy::Agent(agent.clone()),
                crate::agents::names::NamedBy::Jnana => jnana_db::history::NamedBy::Jnana,
            };
            history.record_name(connection, engine, sql, name, by);
        }
    });
}

/// Waits until History has written what is queued (the names an agent just
/// wrote), so a run that reads who named each statement reads them.
pub(super) async fn names_landed(cx: &mut AsyncApp) {
    let Some(history) = cx.update(|cx| jnana_connections::StatementLog::global(cx).read(cx).history()) else { return };
    cx.background_spawn(async move { history.flush() }).await;
}

/// The names Jnana generated among `named`.
pub(super) fn jnana_names(named: &[(String, crate::agents::names::NamedBy)]) -> Vec<String> {
    named.iter().filter(|(_, by)| *by == crate::agents::names::NamedBy::Jnana).map(|(n, _)| n.clone()).collect()
}

/// What happened to each name; `jnana`: the names Jnana generated (14c),
/// which say `named_by: jnana`.
pub(super) fn names_json(answers: &[(String, &'static str)], jnana: &[String]) -> Value {
    json!(answers
        .iter()
        .map(|(name, result)| json!({ "name": name, "result": result, "named_by": if jnana.contains(name) { "jnana" } else { "agent" } }))
        .collect::<Vec<_>>())
}

/// What happened to each name sent for the statements starting in `span`
/// of the file's `text` now, read from the file: `written` (the name sent
/// is above it; `named_by` agent, or jnana for one Jnana made), `kept the
/// name already there` (another `-- jnana:` name was above it before),
/// `kept the existing comment`, or `not named` (a command takes none).
pub(super) fn naming_from_file(text: &str, span: std::ops::Range<usize>, sent: &[String], jnana: &[String], cut: impl Into<Cut>) -> Value {
    let cut = cut.into();
    let engine = cut.engine;
    let stmts: Vec<_> = cut.ranges(text).into_iter().filter(|r| span.contains(&r.start)).collect();
    // Names pair with the statements that take one (commands take none).
    let mut next = 0;
    json!(stmts
        .iter()
        .map(|r| {
            let stmt = text.get(r.clone()).unwrap_or_default();
            let command = jnana_terminal::names::is_command(stmt);
            let asked = if command {
                None
            } else {
                next += 1;
                sent.get(next - 1).filter(|s| !s.is_empty())
            };
            let line = text[..r.start].matches('\n').count() + 1;
            match jnana_db::names::above(text, r.start, engine).0 {
                jnana_db::names::Above::Jnana(n) if asked == Some(&n) => {
                    json!({ "line": line, "name": n, "result": "written", "named_by": if jnana.contains(&n) { "jnana" } else { "agent" } })
                }
                jnana_db::names::Above::Jnana(n) => json!({ "line": line, "name": n, "result": "kept the name already there", "sent": asked }),
                jnana_db::names::Above::OtherComment => json!({ "line": line, "name": null, "result": "kept the existing comment", "sent": asked }),
                jnana_db::names::Above::Nothing if command => {
                    json!({ "line": line, "name": null, "result": "not named (a command)", "sent": asked })
                }
                jnana_db::names::Above::Nothing => json!({ "line": line, "name": null, "result": "not named", "sent": asked }),
            }
        })
        .collect::<Vec<_>>())
}

/// The line a statement wholly above byte `prefix` of `text` ends on, when
/// nothing terminates it before `prefix` (no `;`, nor Oracle's `/` line):
/// SQL inserted there would run into it. `None` when it is terminated,
/// when there is none, or when `prefix` is inside a statement (an edit
/// within it).
pub(super) fn unterminated_above(text: &str, prefix: usize, cut: impl Into<Cut>) -> Option<usize> {
    let cut = cut.into();
    let engine = cut.engine;
    let prefix = prefix.min(text.len());
    let last = cut.ranges(text).into_iter().filter(|r| r.start < prefix).last()?;
    if last.end > prefix {
        return None;
    }
    let between = &text[last.end..prefix];
    let ended = between.trim_start().starts_with(';') || (engine == jnana_db::Engine::Oracle && between.lines().any(|l| l.trim() == "/"));
    (!ended).then(|| text[..last.end].matches('\n').count() + 1)
}

/// The statements of `text` that start in `span` (the edit's bytes), each
/// with the name written above it in the file (null: none): what the edit
/// left there, read back.
pub(super) fn names_in(text: &str, span: std::ops::Range<usize>, cut: impl Into<Cut>) -> Vec<Value> {
    let cut = cut.into();
    let engine = cut.engine;
    cut.ranges(text)
        .into_iter()
        .filter(|r| span.contains(&r.start))
        .map(|r| {
            let name = match jnana_db::names::above(text, r.start, engine).0 {
                jnana_db::names::Above::Jnana(n) => Some(n),
                _ => None,
            };
            json!({ "line": text[..r.start].matches('\n').count() + 1, "name": name })
        })
        .collect()
}

/// `text` (replacing bytes `prefix..rest` of the file's `before`) with a
/// `-- jnana:` line above each of its nameable statements that has nothing
/// above it in the file as it will be. A name above the edited lines (the
/// user's, say) is left to the tab, which keeps a user's name.
pub(super) fn with_names(before: &str, prefix: usize, rest: usize, text: &str, names: &[String], engine: jnana_db::Engine) -> String {
    let (prefix, rest) = (prefix.min(before.len()), rest.clamp(prefix.min(before.len()), before.len()));
    let tail = &before[rest..];
    let joined = if text.is_empty() || text.ends_with('\n') || tail.is_empty() { format!("{}{text}{tail}", &before[..prefix]) } else { format!("{}{text}\n{tail}", &before[..prefix]) };
    // A statement that shares a line with the one before (`SELECT 1;
    // SELECT 2;`) gets no name line: that would split the agent's line.
    let stmts: Vec<_> = crate::agents::names::nameable(&joined, engine).into_iter().filter(|r| r.start >= prefix && r.start < prefix + text.len()).collect();
    let mut edits = Vec::new();
    for (r, name) in stmts.iter().zip(names).filter(|(r, _)| starts_line(&joined, r.start)) {
        if let (jnana_db::names::Above::Nothing, _) = jnana_db::names::above(&joined, r.start, engine)
            && let Some((range, insert)) = jnana_db::names::edit(&joined, r.start, &jnana_db::names::Decision::Add(name.clone()), engine)
            && range.start >= prefix
            && range.end <= prefix + text.len()
        {
            edits.push((range.start - prefix..range.end - prefix, insert));
        }
    }
    let mut out = text.to_string();
    edits.sort_by_key(|(r, _)| std::cmp::Reverse(r.start));
    for (r, s) in edits {
        if out.is_char_boundary(r.start) && out.is_char_boundary(r.end) {
            out.replace_range(r, &s);
        }
    }
    out
}

/// Whether byte `at` of `text` begins its line (only spaces before it).
pub(super) fn starts_line(text: &str, at: usize) -> bool {
    text.get(..at).is_some_and(|before| before.rsplit('\n').next().is_none_or(|l| l.trim().is_empty()))
}

/// The file line (1-based) file statement `ix` (0-based) starts on: its
/// first line of SQL, past blank lines and comments above it (its name).
pub(super) fn statement_line(text: &str, ix: usize, cut: impl Into<Cut>) -> Option<usize> {
    let r = cut.into().ranges(text).into_iter().nth(ix)?;
    let mut at = r.start;
    for line in text.get(r.start..r.end)?.split_inclusive('\n') {
        let t = line.trim();
        if !(t.is_empty() || t.starts_with("--")) {
            at += line.len() - line.trim_start().len();
            break;
        }
        at += line.len();
    }
    Some(text[..at.min(text.len())].matches('\n').count() + 1)
}

/// The name above file statement `ix` (0-based) in `text`, if it has one.
pub(super) fn name_in_file(text: &str, ix: usize, cut: impl Into<Cut>) -> Option<String> {
    let cut = cut.into();
    let engine = cut.engine;
    let r = cut.ranges(text).into_iter().nth(ix)?;
    match jnana_db::names::above(text, r.start, engine).0 {
        jnana_db::names::Above::Jnana(n) => Some(n),
        _ => None,
    }
}
