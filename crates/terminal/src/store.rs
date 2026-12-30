//! A terminal's blocks, inputs and settings, kept across restarts
//! (decision 8; the settings since #76, decision 14): one
//! JSON file per terminal in Jnana's data folder, named by the terminal's id
//! (which the app's saved session keeps with the tab).

use std::path::PathBuf;

use gpui_kit::{App, Global};
use jnana_db::console::ConsoleState;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::block::Block;
use crate::history::Recall;

/// Blocks kept per terminal; older ones are dropped on save.
pub(crate) const KEEP_BLOCKS: usize = 300;
const FOLDER: &str = "terminals";

struct TerminalDir(PathBuf);
impl Global for TerminalDir {}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Saved {
    pub blocks: Vec<Block>,
    #[serde(default)]
    pub recall: Recall,
    /// Where relative paths resolve when no file is running.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<PathBuf>,
    /// The terminal's settings (#76): restored as they were, so a terminal
    /// keeps its LINESIZE, COLUMN formats and variables across restarts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub console: Option<ConsoleState>,
    /// Jnana's own display settings (not the client's), as the sheet set
    /// them; `None` in files from before them: the defaults.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<Display>,
    /// Text typed at the prompt and not yet run: back in the prompt after a
    /// quit (phase 30).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<String>,
    /// The name the tab was given; `None`: the shell numbers it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<TabName>,
}

/// A terminal's given name, and the agent that gave it (`None`: the user).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabName {
    pub text: gpui_kit::SharedString,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
}

/// The prompt text worth keeping: none when blank, or when it may carry a
/// password, which is never written to disk.
pub(crate) fn kept_input(text: &str) -> Option<String> {
    let lower = text.to_lowercase();
    let secret = ["password", "passwd", "identified"].iter().any(|w| lower.contains(w)) || lower.trim_start().starts_with("conn");
    (!text.trim().is_empty() && !secret).then(|| text.to_string())
}

/// The terminal's own display settings, beside the client's (variant D).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Display {
    /// Colour results: values coloured by type.
    pub colour_results: bool,
}

impl Default for Display {
    fn default() -> Self {
        Self { colour_results: true }
    }
}

pub(crate) fn init(cx: &mut App) {
    if cx.has_global::<TerminalDir>() {
        return;
    }
    let dir = jnana_ui::AppPrefs::global(cx)
        .store()
        .map(|s| s.dir().join(FOLDER))
        .unwrap_or_else(|| std::env::temp_dir().join("jnana").join(FOLDER));
    cx.set_global(TerminalDir(dir));
}

/// Puts the terminals' files in `dir` (tests: a folder of each test's own).
pub fn set_dir(dir: PathBuf, cx: &mut App) {
    cx.set_global(TerminalDir(dir));
}

fn path(id: Uuid, cx: &App) -> PathBuf {
    let dir = cx.try_global::<TerminalDir>().map(|d| d.0.clone()).unwrap_or_else(|| std::env::temp_dir().join("jnana").join(FOLDER));
    dir.join(format!("{id}.json"))
}

pub fn load(id: Uuid, cx: &App) -> Saved {
    read(&path(id, cx))
}

/// What of the saved terminal can be read.
fn read(path: &std::path::Path) -> Saved {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) => {
            jnana_db::files::note_read(path, e.kind() == std::io::ErrorKind::NotFound);
            return Saved::default();
        }
    };
    if let Ok(saved) = serde_json::from_slice(&bytes) {
        jnana_db::files::note_read(path, true);
        return saved;
    }
    jnana_db::files::note_read(path, false);
    jnana_db::files::salvage(&bytes).map(|(saved, _)| saved).unwrap_or_default()
}

/// Writes the finished blocks (a running one is left out) and the
/// console's settings.
pub fn save(id: Uuid, blocks: &[Block], recall: &Recall, cwd: Option<&PathBuf>, console: Option<ConsoleState>, display: Display, cx: &App) {
    let (path, saved) = snapshot(id, blocks, recall, cwd, console, display, cx);
    write(&path, &saved);
}

/// What [`save`] writes, and where: taken on the UI thread (a copy), so
/// the slow part, writing it, can run elsewhere ([`Writer`]).
pub fn snapshot(id: Uuid, blocks: &[Block], recall: &Recall, cwd: Option<&PathBuf>, console: Option<ConsoleState>, display: Display, cx: &App) -> (PathBuf, Saved) {
    let finished: Vec<&Block> = blocks.iter().filter(|b| !b.is_running()).collect();
    let skip = finished.len().saturating_sub(KEEP_BLOCKS);
    let saved = Saved { blocks: finished.into_iter().skip(skip).cloned().collect(), recall: recall.clone(), cwd: cwd.cloned(), console, display: Some(display), input: None, name: None };
    (path(id, cx), saved)
}

/// Serialises and writes `saved` to `path` (a temp file, then renamed).
pub fn write(path: &std::path::Path, saved: &Saved) {
    if let Err(e) = try_write(path, saved) {
        log::warn!("terminal: could not save {}: {e}", path.display());
    }
}

/// [`write`], saying whether it failed: closing a connection stops on it.
fn try_write(path: &std::path::Path, saved: &Saved) -> std::io::Result<()> {
    let bytes = serde_json::to_vec(saved).map_err(std::io::Error::other)?;
    // Judged by the read at load: parsing a long terminal again on every save
    // would hold the window up.
    let reads_whole = |_: &[u8]| jnana_db::files::news_of(path).is_none_or(|news| !news.unread);
    jnana_db::files::save(path, reads_whole, || jnana_db::files::replace(path, &bytes))
        .map_err(|e| std::io::Error::other(format!("{e:#}")))
}

/// Whether terminal `id` was saved with text at its prompt that was not run.
pub fn has_input(id: Uuid, cx: &App) -> bool {
    load(id, cx).input.is_some()
}

/// Run 8: one terminal's file writes, in order, from any thread. Each
/// write carries a number; one older than the last written (or than a
/// forget) is skipped, so a slow background write never overwrites a
/// newer one, and nothing brings back a forgotten file.
#[derive(Clone, Default)]
pub struct Writer {
    last: std::sync::Arc<std::sync::Mutex<u64>>,
    next: std::sync::Arc<std::sync::atomic::AtomicU64>,
}

impl Writer {
    /// The number for the next write (taken when its snapshot is).
    pub fn ticket(&self) -> u64 {
        self.next.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1
    }

    /// Writes `saved` unless a newer write (or a forget) came first.
    pub fn write(&self, ticket: u64, path: &std::path::Path, saved: &Saved) -> bool {
        let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
        if ticket <= *last {
            return false;
        }
        write(path, saved);
        *last = ticket;
        true
    }

    /// [`Self::write`], saying whether it failed.
    pub fn try_write(&self, ticket: u64, path: &std::path::Path, saved: &Saved) -> std::io::Result<()> {
        let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
        if ticket <= *last {
            return Ok(());
        }
        try_write(path, saved)?;
        *last = ticket;
        Ok(())
    }

    /// Forgets the file: no write already taken lands after this.
    pub fn forget(&self, path: &std::path::Path) {
        let ticket = self.ticket();
        let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
        *last = (*last).max(ticket);
        let _ = std::fs::remove_file(path);
    }
}

/// The file terminal `id` saves to.
pub fn file(id: Uuid, cx: &App) -> PathBuf {
    path(id, cx)
}

/// Forgets a closed terminal's file.
pub fn forget(id: Uuid, cx: &App) {
    let _ = std::fs::remove_file(path(id, cx));
}

#[cfg(test)]
mod tests {
    use super::*;
    use jnana_db::Engine;
    use jnana_db::console::{Console, ConsoleDefaults, SettingValue};

    #[test]
    fn the_console_settings_come_back() {
        let mut console = Console::new_with(Engine::Oracle, &ConsoleDefaults::jnana(Engine::Oracle));
        let command = console.command_for("linesize", &SettingValue::Int(200)).expect("SET LINESIZE");
        assert!(command.to_ascii_uppercase().contains("LINESIZE 200"), "{command}");
        let state = console.snapshot();
        let saved = Saved { console: Some(state.clone()), ..Saved::default() };
        let back: Saved = serde_json::from_slice(&serde_json::to_vec(&saved).unwrap()).unwrap();
        assert_eq!(back.console, Some(state));
        // A file from before #76 has no settings: the terminal starts from
        // the Preferences defaults.
        let old: Saved = serde_json::from_str(r#"{"blocks":[]}"#).unwrap();
        assert!(old.console.is_none());
        console.restore(back.console.unwrap());
        assert_eq!(console.changed_count(), 0);
    }

    /// A block saved while dry runs existed carries `"dry_run": true` on its
    /// agent. It still loads, and draws as an ordinary statement with
    /// Jnana's added lines noted, with no dry-run flag left to show.
    #[test]
    fn an_old_dry_run_block_loads_as_a_plain_statement() {
        let mut block = Block::new(1, "UPDATE t SET a = 1;".into(), "BEGIN;\nUPDATE t SET a = 1;\nROLLBACK;".into());
        block.agent = Some(serde_json::from_str(r#"{"name":"Claude","reason":"try it","added":["BEGIN;","ROLLBACK;"]}"#).unwrap());
        let mut json = serde_json::to_value(Saved { blocks: vec![block], ..Saved::default() }).unwrap();
        json["blocks"][0]["agent"]["dry_run"] = serde_json::Value::Bool(true);
        let saved: Saved = serde_json::from_slice(&serde_json::to_vec(&json).unwrap()).expect("an old file loads");
        let block = &saved.blocks[0];
        assert_eq!(block.agent.as_ref().map(|a| a.name.as_str()), Some("Claude"));
        let drawn = block.input_with_notes();
        assert!(drawn.contains("BEGIN;  -- sent by Jnana"), "{drawn}");
        assert!(drawn.contains("ROLLBACK;  -- rolled back by Jnana"), "{drawn}");
        assert!(!drawn.to_lowercase().contains("dry"), "{drawn}");
    }
}
