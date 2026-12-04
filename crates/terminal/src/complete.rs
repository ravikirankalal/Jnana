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

struct Candidate {
    label: String,
    insert: String,
    kind: CompletionItemKind,
    detail: Option<String>,
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$' | '#' | '\\')
}

impl CompletionProvider for TerminalCompletions {
    fn completions(&self, text: &Rope, offset: usize, context: CompletionContext, _: &mut Window, cx: &mut App) -> Task<Result<CompletionResponse>> {
        let empty = || Task::ready(Ok(CompletionResponse::Array(Vec::new())));
        let Some(tab) = self.tab.upgrade() else { return empty() };
        let (engine, connection, cwd) = {
            let t = tab.read(cx);
            (t.engine(), t.connection(), t.cwd().to_path_buf())
        };
        let source = text.to_string();
        let before = &source[..offset.min(source.len())];
        let line_start = before.rfind('\n').map_or(0, |i| i + 1);
        let line = &before[line_start..];
        let lower = line.trim_start().to_ascii_lowercase();
        let invoked = context.trigger_kind == CompletionTriggerKind::INVOKED;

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
                return empty();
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
