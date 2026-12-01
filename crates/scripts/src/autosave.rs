//! The autosaver behind a file-backed tab: edits are written about 600 ms
//! after typing stops, through a temp file and a rename, one write at a time
//! and always the newest text.

use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui_kit::{AppContext as _, Context, EventEmitter, Task};

use crate::{fsio, watch};

/// What the file on disk holds compared with the tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveState {
    /// The file holds the tab's text.
    Saved,
    /// An edit is waiting for the debounce, or being written.
    Pending,
    /// The last write failed; [`Autosaver::retry`] tries again.
    Failed(String),
}

/// Reported after each write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AutosaveEvent {
    Saved,
    Failed(String),
}

/// Debounced, atomic writes of one file. Create it with `cx.new`, feed it
/// each edit with [`Autosaver::schedule`] and subscribe to [`AutosaveEvent`]:
///
/// ```ignore
/// let saver = cx.new(|_| Autosaver::new(path));
/// cx.subscribe(&saver, |tab, _, event, cx| tab.on_autosave(event, cx)).detach();
/// saver.update(cx, |saver, cx| saver.schedule(text, cx));
/// ```
///
/// Text still waiting when the autosaver is dropped is written right away.
pub struct Autosaver {
    path: PathBuf,
    state: SaveState,
    /// The newest text not yet on disk (also kept after a failed write, for
    /// Retry).
    pending: Option<String>,
    writing: bool,
    debounce: Option<Task<()>>,
    write: Option<Task<()>>,
}

impl EventEmitter<AutosaveEvent> for Autosaver {}

impl Autosaver {
    /// How long typing must pause before the text is written.
    pub const DELAY: Duration = Duration::from_millis(600);

    /// An autosaver for `path`, which is taken to hold the tab's text now.
    pub fn new(path: PathBuf) -> Self {
        Self { path, state: SaveState::Saved, pending: None, writing: false, debounce: None, write: None }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Points the autosaver at another file (after Save As or a rename). Text
    /// still pending goes to the new path.
    pub fn set_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.path = path;
        cx.notify();
    }

    pub fn state(&self) -> &SaveState {
        &self.state
    }

    /// Whether the file lags behind the tab: a save is pending or failed.
    pub fn is_dirty(&self) -> bool {
        self.state != SaveState::Saved
    }

    /// Writes `text` once typing has paused for [`Self::DELAY`].
    pub fn schedule(&mut self, text: String, cx: &mut Context<Self>) {
        self.pending = Some(text);
        self.set_state(SaveState::Pending, cx);
        self.debounce = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Self::DELAY).await;
            _ = this.update(cx, |this, cx| {
                this.debounce = None;
                this.start_write(cx);
            });
        }));
    }

    /// Writes `text` now (⌘S, or the first save of a new file).
    pub fn save_now(&mut self, text: String, cx: &mut Context<Self>) {
        self.pending = Some(text);
        self.set_state(SaveState::Pending, cx);
        self.flush(cx);
    }

    /// Writes any pending text now instead of after the debounce.
    pub fn flush(&mut self, cx: &mut Context<Self>) {
        self.debounce = None;
        self.start_write(cx);
    }

    /// Tries the failed write again.
    pub fn retry(&mut self, cx: &mut Context<Self>) {
        if matches!(self.state, SaveState::Failed(_)) {
            self.set_state(SaveState::Pending, cx);
            self.flush(cx);
        }
    }

    /// Drops pending text without writing it (the tab reloaded from disk).
    pub fn discard(&mut self, cx: &mut Context<Self>) {
        self.pending = None;
        self.debounce = None;
        if !self.writing {
            self.set_state(SaveState::Saved, cx);
        }
    }

    fn set_state(&mut self, state: SaveState, cx: &mut Context<Self>) {
        if self.state != state {
            self.state = state;
            cx.notify();
        }
    }

    fn start_write(&mut self, cx: &mut Context<Self>) {
        if self.writing {
            // The running write starts the next one when it ends.
            return;
        }
        let Some(text) = self.pending.take() else { return };
        self.writing = true;
        let path = self.path.clone();
        // Before the write, so the watcher sees the file already as ours.
        watch::note_contents(&path, text.as_bytes());
        let write = cx.background_spawn({
            let path = path.clone();
            let text = text.clone();
            async move { fsio::write_atomic(&path, text.as_bytes()) }
        });
        self.write = Some(cx.spawn(async move |this, cx| {
            let result = write.await;
            _ = this.update(cx, |this, cx| this.finish_write(path, text, result, cx));
        }));
    }

    fn finish_write(&mut self, path: PathBuf, text: String, result: std::io::Result<()>, cx: &mut Context<Self>) {
        self.writing = false;
        self.write = None;
        match result {
            Ok(()) => {
                crate::note_written(&path, cx);
                if self.pending.is_some() {
                    // Newer text arrived meanwhile: write it unless its
                    // debounce is still running.
                    if self.debounce.is_none() {
                        self.start_write(cx);
                    }
                } else {
                    self.set_state(SaveState::Saved, cx);
                    cx.emit(AutosaveEvent::Saved);
                }
            }
            Err(e) => {
                let reason = describe_error(&e);
                log::warn!("scripts: couldn't save {}: {e}", path.display());
                // Keep the text for Retry unless newer text replaced it.
                if self.pending.is_none() {
                    self.pending = Some(text);
                }
                self.debounce = None;
                self.set_state(SaveState::Failed(reason.clone()), cx);
                cx.emit(AutosaveEvent::Failed(reason));
            }
        }
    }
}

impl Drop for Autosaver {
    fn drop(&mut self) {
        // Closing a tab must not lose its last edit.
        if let Some(text) = self.pending.take() {
            watch::note_contents(&self.path, text.as_bytes());
            if let Err(e) = fsio::write_atomic(&self.path, text.as_bytes()) {
                log::warn!("scripts: couldn't save {} on close: {e}", self.path.display());
            }
        }
    }
}

/// A short reason for the "Couldn't save" bar.
fn describe_error(e: &std::io::Error) -> String {
    use std::io::ErrorKind::*;
    match e.kind() {
        PermissionDenied => "Permission denied".into(),
        NotFound => "The folder no longer exists".into(),
        StorageFull => "The disk is full".into(),
        ReadOnlyFilesystem => "The disk is read-only".into(),
        _ => e.to_string(),
    }
}

/// Writes `text` to `path` now, atomically, as Jnana's own change (for a
/// first save or Save As outside an [`Autosaver`]).
pub fn write_script(path: &Path, text: &str) -> std::io::Result<()> {
    watch::note_contents(path, text.as_bytes());
    fsio::write_atomic(path, text.as_bytes())
}

/// Reads a script and records its text as Jnana's own, so the watcher only
/// reports later outside changes.
pub fn read_script(path: &Path) -> std::io::Result<String> {
    let bytes = std::fs::read(path)?;
    watch::note_contents(path, &bytes);
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}
