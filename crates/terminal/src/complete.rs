//! Completion as you type at the prompt: file paths after a file command,
//! the client's commands, then SQL keywords and the catalog's names.

use anyhow::Result;
use gpui_kit::component::input::{CompletionProvider, Rope, RopeExt as _};
use gpui_kit::{App, Task, WeakEntity, Window};
use jnana_connections::SchemaCatalog;
use jnana_db::Engine;
use lsp_types::{CompletionContext, CompletionItem, CompletionItemKind, CompletionResponse, CompletionTextEdit, CompletionTriggerKind, TextEdit};

use crate::files;
use crate::tab::TerminalTab;

const MAX_ITEMS: usize = 200;

/// Commands that take a file path, per engine.
fn file_commands(engine: Engine) -> &'static [&'static str] {
    match engine {
        Engine::Postgres => &["\\i ", "\\ir ", "\\o ", "\\w ", "\\e "],
        Engine::MySql => &["source ", "\\. ", "tee "],
        Engine::Oracle => &["@@", "@", "start ", "spool ", "get ", "save "],
    }
}

/// Whether `lower_line` (the line, trimmed, lower case) starts with a
/// command that takes a file path.
pub(crate) fn is_file_command(engine: Engine, lower_line: &str) -> bool {
    file_commands(engine).iter().any(|c| lower_line.starts_with(*c))
}

/// The client's own commands, with a word on each.
fn commands(engine: Engine) -> &'static [(&'static str, &'static str)] {
    match engine {
        Engine::Postgres => &[
            ("\\d", "describe"),
            ("\\dt", "tables"),
            ("\\dv", "views"),
            ("\\df", "functions"),
            ("\\dn", "schemas"),
            ("\\du", "roles"),
            ("\\l", "databases"),
            ("\\x", "expanded output"),
            ("\\timing", "show timing"),
            ("\\pset", "output options"),
            ("\\g", "run"),
            ("\\gx", "run, expanded"),
            ("\\watch", "run repeatedly"),
            ("\\i", "run a file"),
            ("\\ir", "run a file, relative"),
            ("\\o", "output to a file"),
            ("\\w", "write the statement"),
            ("\\e", "edit in the scratch tab"),
            ("\\copy", "copy data to or from a file"),
            ("\\set", "set a variable"),
            ("\\echo", "print text"),
            ("\\?", "commands"),
            ("\\h", "SQL help"),
        ],
        Engine::MySql => &[
            ("use", "database"),
            ("source", "run a file"),
            ("tee", "output to a file"),
            ("notee", "stop writing output"),
            ("warnings", "show warnings"),
            ("status", "connection status"),
            ("delimiter", "statement delimiter"),
            ("help", "commands"),
        ],
        Engine::Oracle => &[
            ("DESCRIBE", "describe"),
            ("PROMPT", "print text"),
            ("SPOOL", "output to a file"),
            ("SET SERVEROUTPUT ON", "DBMS_OUTPUT"),
            ("SET LINESIZE", "line width"),
            ("SET PAGESIZE", "page length"),
            ("SET TIMING ON", "show timing"),
            ("SHOW USER", "current user"),
            ("SHOW ERRORS", "compile errors"),
            ("DEFINE", "substitution variable"),
            ("VARIABLE", "bind variable"),
            ("PRINT", "print a bind variable"),
            ("EXEC", "run a procedure"),
            ("START", "run a file"),
            ("GET", "load a file"),
            ("SAVE", "write the statement"),
            ("EDIT", "edit in the scratch tab"),
            ("WHENEVER SQLERROR", "on error"),
        ],
    }
}

pub struct TerminalCompletions {
    tab: WeakEntity<TerminalTab>,
}

impl TerminalCompletions {
    pub fn new(tab: WeakEntity<TerminalTab>) -> Self {
        Self { tab }
    }
}

pub(crate) struct Candidate {
    pub(crate) label: String,
    pub(crate) insert: String,
    kind: CompletionItemKind,
    detail: Option<String>,
}

impl Candidate {
    /// The quiet kind word the suggestion list shows (phase 13c): keyword,
    /// command, or the object's kind (table, view…).
    pub(crate) fn kind_word(&self) -> String {
        if self.kind == CompletionItemKind::KEYWORD {
            "keyword".into()
        } else if self.kind == CompletionItemKind::FUNCTION {
            "command".into()
        } else {
            self.detail.as_deref().and_then(|d| d.split(" · ").next()).unwrap_or("name").to_string()
        }
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$' | '#' | '\\')
}

/// What Tab does with the word being typed (`typed`) and the candidates'
/// texts, as psql's and SQL*Plus's Tab does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TabAction {
    /// No candidate: nothing happens (Tab never inserts spaces here).
    Nothing,
    /// One candidate: it replaces the word.
    Complete(String),
    /// Several: the word becomes their longer common prefix (when there is
    /// one) and the menu opens.
    Menu(Option<String>),
}

/// Tab at the prompt with no menu open (see [`TabAction`]). Candidates are
/// compared ignoring case; the inserted text is the first candidate's.
pub(crate) fn tab_action(typed: &str, inserts: &[String]) -> TabAction {
    let mut distinct: Vec<&String> = Vec::new();
    for s in inserts {
        if !distinct.iter().any(|d| d.eq_ignore_ascii_case(s)) {
            distinct.push(s);
        }
    }
    match distinct.as_slice() {
        [] => TabAction::Nothing,
        [one] => TabAction::Complete((*one).clone()),
        [first, rest @ ..] => {
            let mut len = first.len();
            for other in rest {
                let common = first
                    .char_indices()
                    .zip(other.chars())
                    .take_while(|((_, a), b)| a.to_lowercase().eq(b.to_lowercase()))
                    .last()
                    .map_or(0, |((i, a), _)| i + a.len_utf8());
                len = len.min(common);
            }
            let prefix = &first[..len];
            TabAction::Menu((prefix.chars().count() > typed.chars().count()).then(|| prefix.to_string()))
        }
    }
}

/// The candidates for the text before the cursor (`before`), and where the
/// text they replace starts. `invoked`: asked for (Tab, a shortcut), not
/// typed, so a short word still gets candidates.
pub(crate) fn candidates(tab: &TerminalTab, before: &str, invoked: bool, cx: &App) -> (usize, Vec<Candidate>) {
    let (engine, connection, cwd) = (tab.engine(), tab.connection(), tab.cwd().to_path_buf());
    let offset = before.len();
    let line_start = before.rfind('\n').map_or(0, |i| i + 1);
    let line = &before[line_start..];
    let lower = line.trim_start().to_ascii_lowercase();

    let mut candidates = Vec::new();
    let start;
    if let Some(cmd) = file_commands(engine).iter().find(|c| lower.starts_with(*c)) {
        // A file path: everything after the command.
        let typed = &line.trim_start()[cmd.len()..];
        start = offset - typed.len();
        for p in files::complete_path(typed.trim_matches('\''), &cwd) {
            let dir = p.ends_with('/');
            candidates.push(Candidate {
                label: p.clone(),
                insert: p,
                kind: if dir { CompletionItemKind::FOLDER } else { CompletionItemKind::FILE },
                detail: Some(if dir { "folder".into() } else { "file".into() }),
            });
        }
    } else {
        let word_start = before.char_indices().rev().take_while(|(_, c)| is_word(*c)).last().map_or(before.len(), |(i, _)| i);
        start = word_start;
        let prefix = &before[word_start..];
        if !invoked && prefix.chars().count() < 2 {
            return (start, Vec::new());
        }
        let at_line_start = before[line_start..word_start].trim().is_empty();
        let matches = |label: &str| label.to_lowercase().starts_with(&prefix.to_lowercase());
        if at_line_start {
            for (cmd, what) in commands(engine) {
                if matches(cmd) {
                    candidates.push(Candidate { label: cmd.to_string(), insert: cmd.to_string(), kind: CompletionItemKind::FUNCTION, detail: Some(what.to_string()) });
                }
            }
        }
        if !prefix.starts_with('\\') {
            if let Some(snapshot) = SchemaCatalog::global(cx).read(cx).snapshot(connection) {
                for o in snapshot.objects.iter().filter(|o| matches(&o.name)) {
                    candidates.push(Candidate {
                        label: o.name.clone(),
                        insert: o.name.clone(),
                        kind: CompletionItemKind::STRUCT,
                        detail: Some(format!("{} · {}", o.kind.label(), o.schema)),
                    });
                }
            }
            for k in jnana_db::sql::completion_keywords().filter(|k| matches(k)) {
                candidates.push(Candidate { label: k.to_string(), insert: k.to_string(), kind: CompletionItemKind::KEYWORD, detail: None });
            }
        }
    }
    candidates.truncate(MAX_ITEMS);
    (start, candidates)
}

impl CompletionProvider for TerminalCompletions {
    fn completions(&self, text: &Rope, offset: usize, context: CompletionContext, _: &mut Window, cx: &mut App) -> Task<Result<CompletionResponse>> {
        let Some(tab) = self.tab.upgrade() else { return Task::ready(Ok(CompletionResponse::Array(Vec::new()))) };
        let source = text.to_string();
        let before = &source[..offset.min(source.len())];
        // Phase 13c: SQL's names are in the suggestion list now; this menu
        // stays for file paths and the client's commands (and for all of it
        // while suggestions are off in the terminal).
        let suggesting = jnana_ui::AppPrefs::global(cx).suggestions().terminal;
        if suggesting && crate::tab::prompt_mode(tab.read(cx).engine(), before) == crate::tab::PromptMode::Sql {
            return Task::ready(Ok(CompletionResponse::Array(Vec::new())));
        }
        let invoked = context.trigger_kind == CompletionTriggerKind::INVOKED;
        let (start, candidates) = candidates(tab.read(cx), before, invoked, cx);
        let offset = before.len();
        let range = lsp_types::Range { start: text.offset_to_position(start), end: text.offset_to_position(offset) };
        let items = candidates
            .into_iter()
            .enumerate()
            .map(|(i, c)| CompletionItem {
                label: c.label,
                kind: Some(c.kind),
                detail: c.detail,
                sort_text: Some(format!("{i:04}")),
                text_edit: Some(CompletionTextEdit::Edit(TextEdit { range, new_text: c.insert })),
                ..Default::default()
            })
            .collect();
        Task::ready(Ok(CompletionResponse::Array(items)))
    }

    fn is_completion_trigger(&self, _: usize, new_text: &str, _: &mut App) -> bool {
        new_text.chars().last().is_some_and(|c| is_word(c) || c == '/' || c == '.')
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn tab_completes_like_the_clients() {
        assert_eq!(tab_action("cust", &[]), TabAction::Nothing);
        assert_eq!(tab_action("cust", &s(&["customers"])), TabAction::Complete("customers".into()));
        // The same name twice (a table and a keyword, any case) is one.
        assert_eq!(tab_action("cust", &s(&["customers", "CUSTOMERS"])), TabAction::Complete("customers".into()));
        assert_eq!(tab_action("cu", &s(&["customers", "customer_notes"])), TabAction::Menu(Some("customer".into())));
        assert_eq!(tab_action("customer", &s(&["customers", "customer_notes"])), TabAction::Menu(None));
        assert_eq!(tab_action("s", &s(&["SELECT", "SET", "select_list"])), TabAction::Menu(Some("SE".into())));
    }
}
