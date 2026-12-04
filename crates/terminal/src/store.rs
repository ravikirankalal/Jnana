//! A terminal's blocks and inputs, kept across restarts (decision 8): one
//! JSON file per terminal in Jnana's data folder, named by the terminal's id
//! (which the app's saved session keeps with the tab).

use std::path::PathBuf;

use gpui_kit::{App, Global};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::block::Block;
use crate::history::Recall;

/// Blocks kept per terminal; older ones are dropped on save.
const KEEP_BLOCKS: usize = 300;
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
    std::fs::read(path(id, cx)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Writes the finished blocks (a running one is left out).
pub fn save(id: Uuid, blocks: &[Block], recall: &Recall, cwd: Option<&PathBuf>, cx: &App) {
    let finished: Vec<Block> = blocks.iter().filter(|b| !b.is_running()).cloned().collect();
    let skip = finished.len().saturating_sub(KEEP_BLOCKS);
    let saved = Saved { blocks: finished.into_iter().skip(skip).collect(), recall: recall.clone(), cwd: cwd.cloned() };
    let path = path(id, cx);
    let write = || -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec(&saved).map_err(std::io::Error::other)?)?;
        std::fs::rename(&tmp, &path)
    };
    if let Err(e) = write() {
        log::warn!("terminal: could not save {}: {e}", path.display());
    }
}

/// Forgets a closed terminal's file.
pub fn forget(id: Uuid, cx: &App) {
    let _ = std::fs::remove_file(path(id, cx));
}
