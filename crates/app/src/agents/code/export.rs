//! The Activity export (docs/PHASE17.md, decision 9 and 17k): one JSON
//! object per row (`ActivityEntry::export_json`: the agent's name, reason
//! and a code run's debug reference), and for a code run's rows what the
//! agent was told about the run, verbatim (`told`) and in plain words
//! (`told_text`, AnswerText's line). Nothing here is drawn.

use std::io::Write as _;
use std::path::Path;

use gpui_kit::App;
use jnana_db::ActivityEntry;
use serde_json::Value;

use super::run::CodeRuns;

/// One row of the export.
pub fn row(entry: &ActivityEntry, cx: &App) -> Value {
    let mut out = entry.export_json();
    let run = out.get("code_run").and_then(Value::as_str).and_then(jnana_db::CodeRunId::parse);
    if let Some(id) = run
        && let Some(told) = CodeRuns::try_global(cx).and_then(|r| r.read(cx).get(id).and_then(|run| run.ended.as_ref().map(|e| e.answer.clone())))
        && let Some(o) = out.as_object_mut()
    {
        o.insert("told_text".into(), Value::String(jnana_ui::AnswerText::line(&told)));
        o.insert("told".into(), told);
    }
    out
}

/// Every row Activity keeps now, as `.jsonl` text.
pub fn jsonl(cx: &App) -> String {
    let Some(log) = jnana_connections::StatementLog::try_global(cx) else { return String::new() };
    let page = log.read(cx).read(0, usize::MAX);
    let mut text = String::new();
    for entry in &page.entries {
        text.push_str(&row(entry, cx).to_string());
        text.push('\n');
    }
    text
}

/// Writes the export to `path`.
pub fn write(path: &Path, cx: &App) -> std::io::Result<()> {
    let mut f = std::fs::File::create(path)?;
    f.write_all(jsonl(cx).as_bytes())
}
