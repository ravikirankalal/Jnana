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
    /// Nothing was written: the file holds this, which Jnana neither read nor
    /// wrote. The owner asks, and drops the waiting text.
    Changed(String),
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

    /// `text` has just been written by other means (⌘S): nothing waits,
    /// except that a write under way would land over it, so it goes again
    /// after that one.
    pub fn written(&mut self, text: String, cx: &mut Context<Self>) {
        self.discard(cx);
        if self.writing {
            self.pending = Some(text);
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
        let before = watch::known(&path);
        watch::note_contents(&path, text.as_bytes());
        let write = cx.background_spawn({
            let path = path.clone();
            let text = text.clone();
            // The file is read first: one changed elsewhere is left alone,
            // whether or not a watcher saw it.
            async move {
                match watch::changed_elsewhere(&path, before, text.as_bytes()) {
                    Some(found) => Ok(Some(found)),
                    None => fsio::write_atomic(&path, text.as_bytes()).map(|()| None),
                }
            }
        });
        self.write = Some(cx.spawn(async move |this, cx| {
            let result = write.await;
            _ = this.update(cx, |this, cx| this.finish_write(path, text, before, result, cx));
        }));
    }

    fn finish_write(&mut self, path: PathBuf, text: String, before: Option<u64>, result: std::io::Result<Option<Vec<u8>>>, cx: &mut Context<Self>) {
        self.writing = false;
        self.write = None;
        if !matches!(result, Ok(None)) {
            // `text` is not in the file.
            watch::set_known(&path, before);
        }
        match result {
            Ok(Some(found)) => {
                log::warn!("scripts: {} changed on disk: not written over", path.display());
                self.pending = None;
                self.debounce = None;
                cx.emit(AutosaveEvent::Changed(String::from_utf8_lossy(&found).into_owned()));
            }
            Ok(None) => {
                if path != self.path {
                    self.settle_moved_write(&path, &text);
                }
                let written = self.path.clone();
                crate::note_written(&written, cx);
                if self.pending.is_some() {
                    // The file holds this write's text, also where a ⌘S wrote
                    // newer text before it landed.
                    watch::note_contents(&written, text.as_bytes());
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

    /// The file was renamed (the Scripts view, a tab's Rename) while `text`
    /// was being written to its old path `old`, which the write may have put
    /// back. That copy must not linger as a second script: it moves to the
    /// new path when its text is the one Jnana means the new path to hold
    /// (or nothing is there yet), else it goes (the new path holds newer
    /// text, written since).
    fn settle_moved_write(&self, old: &Path, text: &str) {
        if !std::fs::read(old).is_ok_and(|bytes| bytes == text.as_bytes()) {
            return;
        }
        let result = if watch::is_own_contents(&self.path, text.as_bytes()) || !self.path.exists() {
            watch::note_contents(&self.path, text.as_bytes());
            std::fs::rename(old, &self.path)
        } else {
            std::fs::remove_file(old)
        };
        if let Err(e) = result {
            log::warn!("scripts: couldn't tidy {} after a rename: {e}", old.display());
        }
    }
}

impl Drop for Autosaver {
    fn drop(&mut self) {
        // Closing a tab must not lose its last edit.
        if let Some(text) = self.pending.take() {
            // Not over another program's text. (While a write is landing the
            // file still holds the one before it.)
            if !self.writing && watch::changed_elsewhere(&self.path, watch::known(&self.path), text.as_bytes()).is_some() {
                log::warn!("scripts: {} changed on disk: not written over on close", self.path.display());
                return;
            }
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
        _ => jnana_ui::io_words(e),
    }
}

/// Writes `text` to `path` now, atomically, as Jnana's own change (for a
/// first save or Save As outside an [`Autosaver`]).
pub fn write_script(path: &Path, text: &str) -> std::io::Result<()> {
    if not_utf8(path) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, NOT_UTF8));
    }
    let before = watch::known(path);
    watch::note_contents(path, text.as_bytes());
    fsio::write_atomic(path, text.as_bytes()).inspect_err(|_| watch::set_known(path, before))
}

/// Why a file that isn't UTF-8 text is never written over: read as text, its
/// other letters are lost.
pub const NOT_UTF8: &str = "it isn\u{2019}t UTF-8 text";

/// Whether the file at `path` is there and can't be read exactly.
pub fn not_utf8(path: &Path) -> bool {
    std::fs::read(path).is_ok_and(|bytes| std::str::from_utf8(&bytes).is_err())
}

/// Reads a script and records its text as Jnana's own, so the watcher only
/// reports later outside changes.
pub fn read_script(path: &Path) -> std::io::Result<String> {
    let bytes = std::fs::read(path)?;
    watch::note_contents(path, &bytes);
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
mod tests {
    //! A write still running when the file is renamed: the background
    //! write lands on the old path only once the test lets it run.

    use gpui_kit::TestAppContext;

    use super::*;

    fn dir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("jnana-autosave-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn read(path: &Path) -> String {
        std::fs::read_to_string(path).unwrap()
    }

    #[gpui_kit::test]
    fn a_write_racing_a_rename_ends_up_at_the_new_path(cx: &mut TestAppContext) {
        let dir = dir();
        let (old, new) = (dir.join("Query 1.sql"), dir.join("daily.sql"));
        std::fs::write(&old, "v1").unwrap();
        let saver = cx.new(|_| Autosaver::new(old.clone()));
        saver.update(cx, |s, cx| s.save_now("v2".into(), cx));
        // The Scripts view renames the file before the write lands.
        crate::rename_entry(&old, "daily.sql").unwrap();
        saver.update(cx, |s, cx| s.set_path(new.clone(), cx));
        cx.run_until_parked();
        assert!(!old.exists(), "no second copy under the old name");
        assert_eq!(read(&new), "v2", "the newest text is at the new path");
        assert_eq!(saver.read_with(cx, |s, _| s.state().clone()), SaveState::Saved);
    }

    #[gpui_kit::test]
    fn an_older_write_never_replaces_newer_text_after_a_rename(cx: &mut TestAppContext) {
        let dir = dir();
        let (old, new) = (dir.join("Query 1.sql"), dir.join("daily.sql"));
        std::fs::write(&old, "v1").unwrap();
        let saver = cx.new(|_| Autosaver::new(old.clone()));
        saver.update(cx, |s, cx| s.save_now("v2".into(), cx));
        // ⌘S writes the newest text at once, then the name is confirmed.
        write_script(&old, "v3").unwrap();
        crate::rename_entry(&old, "daily.sql").unwrap();
        saver.update(cx, |s, cx| s.set_path(new.clone(), cx));
        cx.run_until_parked();
        assert!(!old.exists(), "no second copy under the old name");
        assert_eq!(read(&new), "v3");
    }

    #[gpui_kit::test]
    fn a_save_by_hand_during_a_write_lands_last(cx: &mut TestAppContext) {
        let path = dir().join("daily.sql");
        std::fs::write(&path, "v1").unwrap();
        read_script(&path).unwrap();
        let saver = cx.new(|_| Autosaver::new(path.clone()));
        saver.update(cx, |s, cx| s.save_now("v2".into(), cx));
        // ⌘S while that write is under way.
        write_script(&path, "v3").unwrap();
        saver.update(cx, |s, cx| s.written("v3".into(), cx));
        cx.run_until_parked();
        assert_eq!(read(&path), "v3");
        // And the next autosave sees no other program's text.
        saver.update(cx, |s, cx| s.save_now("v4".into(), cx));
        cx.run_until_parked();
        assert_eq!(read(&path), "v4");
    }

    #[gpui_kit::test]
    fn a_write_to_a_path_renamed_before_it_existed_moves_there(cx: &mut TestAppContext) {
        let dir = dir();
        let (old, new) = (dir.join("Query 1.sql"), dir.join("daily.sql"));
        let saver = cx.new(|_| Autosaver::new(old.clone()));
        saver.update(cx, |s, cx| s.save_now("v1".into(), cx));
        saver.update(cx, |s, cx| s.set_path(new.clone(), cx));
        cx.run_until_parked();
        assert!(!old.exists());
        assert_eq!(read(&new), "v1");
    }
}
