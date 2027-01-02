//! The autosaver behind a file-backed tab: edits are written about 600 ms
//! after typing stops, and at the latest about 3 s after the first key not yet
//! written where typing goes on, through a temp file and a rename, one write
//! at a time and always the newest text.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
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
    /// A write landed: the file holds this text, whether or not newer text
    /// waits.
    Wrote(String),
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
    /// The text of the write under way.
    in_flight: Option<String>,
    /// The fingerprint of what the file holds as far as this saver knows:
    /// what its tab read or it wrote. A write goes over that alone, also
    /// where another tab of Jnana's wrote since.
    own: Option<u64>,
    /// The fingerprint of the text being written: the file may hold it before
    /// `own` says so. Kept where a discard drops `in_flight`.
    being_written: Option<u64>,
    /// Counts the writes made around the one under way: that one, not yet
    /// started, then never happens.
    generation: Arc<AtomicU64>,
    debounce: Option<Task<()>>,
    /// Runs from the first text not yet written, however typing goes on.
    longest: Option<Task<()>>,
    /// That wait is over, and its text not yet handed to a write.
    overdue: bool,
    /// A composition (IME, a dead accent) is under way in the editor.
    composing: bool,
    write: Option<Task<()>>,
}

impl EventEmitter<AutosaveEvent> for Autosaver {}

/// What a write on its way came to.
enum Wrote {
    Done,
    /// Nothing written: the file holds this.
    Refused(Vec<u8>),
    /// Nothing written: newer text went in before it started.
    Superseded,
    Failed(std::io::Error),
}

/// One lock for each file, whatever its spelling: a check and its write are
/// never split by another write of Jnana's.
fn write_lock(path: &Path) -> Arc<Mutex<()>> {
    // Looked up before the registry is locked: a folder that hangs holds up
    // its own files alone.
    let key = fsio::canonical(path);
    locks().entry(key).or_default().clone()
}

fn locks() -> MutexGuard<'static, HashMap<PathBuf, Arc<Mutex<()>>>> {
    static LOCKS: LazyLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> = LazyLock::new(Default::default);
    LOCKS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What has been taken away, in order.
static REMOVED: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

fn removed() -> MutexGuard<'static, Vec<PathBuf>> {
    REMOVED.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Runs `remove`, which takes `path` (a file or a folder) away, between
/// writes: one that has started lands first, one asked for before never
/// happens, so nothing comes back.
pub fn removing<T, E>(path: &Path, remove: impl FnOnce() -> Result<T, E>) -> Result<T, E> {
    let gone = fsio::canonical(path);
    let mut under: Vec<_> = locks().iter().filter(|(file, _)| file.starts_with(&gone)).map(|(file, lock)| (file.clone(), lock.clone())).collect();
    // Always in path order: two removals, one inside the other, can't wait on
    // each other.
    under.sort_by(|a, b| a.0.cmp(&b.0));
    let _held: Vec<_> = under.iter().map(|(_, lock)| lock.lock().unwrap_or_else(PoisonError::into_inner)).collect();
    let done = remove();
    // Only what really went counts as gone; else the waiting writes happen.
    if done.is_ok() {
        removed().push(gone);
    }
    done
}

impl Autosaver {
    /// How long typing must pause before the text is written.
    pub const DELAY: Duration = Duration::from_millis(600);

    /// The longest a text waits while typing goes on.
    pub const LONGEST: Duration = Duration::from_secs(3);

    /// How much longer a composition under way is waited for, in steps of
    /// [`Self::COMPOSING_STEP`].
    const COMPOSING_STEPS: usize = 40;
    const COMPOSING_STEP: Duration = Duration::from_millis(50);

    /// An autosaver for `path`, which is taken to hold the tab's text now.
    pub fn new(path: PathBuf) -> Self {
        let own = watch::known(&path);
        Self { path, state: SaveState::Saved, pending: None, writing: false, in_flight: None, own, being_written: None, generation: Arc::default(), debounce: None, longest: None, overdue: false, composing: false, write: None }
    }

    /// The tab took the file's `bytes`: writing over them loses nothing.
    pub fn holds(&mut self, bytes: &[u8]) {
        self.own = Some(fsio::fingerprint(bytes));
        watch::note_contents(&self.path, bytes);
    }

    /// Whether the file's `bytes` are what this saver's tab read or wrote, or
    /// is writing.
    pub fn is_own(&self, bytes: &[u8]) -> bool {
        let found = Some(fsio::fingerprint(bytes));
        self.own == found || self.being_written == found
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

    /// Whether a write is on its way: the file may already hold other text
    /// than was last said.
    pub fn is_writing(&self) -> bool {
        self.writing
    }

    /// Writes `text` once typing has paused for [`Self::DELAY`], or, where it
    /// goes on, [`Self::LONGEST`] after the first text not yet written.
    pub fn schedule(&mut self, text: String, cx: &mut Context<Self>) {
        self.pending = Some(text);
        self.set_state(SaveState::Pending, cx);
        self.debounce = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Self::DELAY).await;
            _ = this.update(cx, |this, cx| {
                this.debounce = None;
                if this.pending.is_some() {
                    this.start_write(cx);
                } else if !this.writing && this.state == SaveState::Pending {
                    // Written while typing went on; it has stopped now.
                    this.set_state(SaveState::Saved, cx);
                    cx.emit(AutosaveEvent::Saved);
                }
            });
        }));
        if self.longest.is_none() {
            self.longest = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Self::LONGEST).await;
                // A composition is not cut, nor waited for without end.
                for _ in 0..Self::COMPOSING_STEPS {
                    if !this.read_with(cx, |this, _| this.composing).unwrap_or(false) {
                        break;
                    }
                    cx.background_executor().timer(Self::COMPOSING_STEP).await;
                }
                _ = this.update(cx, |this, cx| {
                    this.overdue = true;
                    this.start_write(cx);
                });
            }));
        }
    }

    /// Whether the editor is composing a letter now (IME, a dead accent).
    pub fn set_composing(&mut self, composing: bool) {
        self.composing = composing;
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
        // Nor is the write under way's text the newest any more: closing
        // must not write it again.
        self.in_flight = None;
        self.debounce = None;
        self.longest = None;
        self.overdue = false;
        if !self.writing {
            self.set_state(SaveState::Saved, cx);
        }
    }

    /// Writes `text` on the spot (⌘S, closing). A write under way that has
    /// started is waited for; one that hasn't never happens: the older text
    /// can't land after this one.
    pub fn write_through(&mut self, text: &str, cx: &mut Context<Self>) -> std::io::Result<()> {
        {
            let lock = write_lock(&self.path);
            let _held = lock.lock().unwrap_or_else(PoisonError::into_inner);
            self.generation.fetch_add(1, Ordering::SeqCst);
            write_script(&self.path, text)?;
        }
        self.own = Some(fsio::fingerprint(text.as_bytes()));
        self.discard(cx);
        Ok(())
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
        // The next text not written starts the longest wait anew.
        self.longest = None;
        self.overdue = false;
        self.writing = true;
        self.in_flight = Some(text.clone());
        self.being_written = Some(fsio::fingerprint(text.as_bytes()));
        let path = self.path.clone();
        // Before the write, so the watcher sees the file already as ours.
        let before = watch::known(&path);
        watch::note_write(&path, text.as_bytes());
        let (own, generation) = (self.own, self.generation.clone());
        let mine = generation.load(Ordering::SeqCst);
        let removals = removed().len();
        let write = cx.background_spawn({
            let path = path.clone();
            let text = text.clone();
            async move {
                let lock = write_lock(&path);
                let _held = lock.lock().unwrap_or_else(PoisonError::into_inner);
                let file = fsio::canonical(&path);
                let taken = removed().iter().skip(removals).any(|gone| file.starts_with(gone));
                if taken || generation.load(Ordering::SeqCst) != mine {
                    return Wrote::Superseded;
                }
                // The file is read first: one changed elsewhere is left
                // alone, whether or not a watcher saw it.
                match watch::changed_elsewhere(&path, own, text.as_bytes()) {
                    Some(found) => Wrote::Refused(found),
                    None => fsio::write_atomic(&path, text.as_bytes()).map_or_else(Wrote::Failed, |()| Wrote::Done),
                }
            }
        });
        self.write = Some(cx.spawn(async move |this, cx| {
            let wrote = write.await;
            _ = this.update(cx, |this, cx| this.finish_write(path, text, before, own, mine, wrote, cx));
        }));
    }

    /// `own_then`: what the file held as far as the saver knew when this
    /// write started.
    fn finish_write(&mut self, path: PathBuf, text: String, before: Option<u64>, own_then: Option<u64>, mine: u64, wrote: Wrote, cx: &mut Context<Self>) {
        self.writing = false;
        self.being_written = None;
        self.write = None;
        // Discarded meanwhile (Reload): the text is not to be tried again.
        let discarded = self.in_flight.take().is_none();
        // Newer text was written around this one: what it came to no longer
        // says what the file holds.
        let overtaken = self.generation.load(Ordering::SeqCst) != mine;
        // A write to a path renamed meanwhile counts only once its text
        // stands at the new one.
        let wrote = match wrote {
            Wrote::Done if path != self.path => self.settle_moved_write(&path, &text).map_or_else(Wrote::Failed, |()| Wrote::Done),
            other => other,
        };
        if !overtaken && !discarded && !matches!(wrote, Wrote::Done) {
            // `text` is not in the file.
            watch::set_known(&path, before);
        }
        match wrote {
            Wrote::Refused(found) if !overtaken => {
                log::warn!("scripts: {} changed on disk: not written over", path.display());
                self.pending = None;
                self.debounce = None;
                self.longest = None;
                self.overdue = false;
                cx.emit(AutosaveEvent::Changed(String::from_utf8_lossy(&found).into_owned()));
            }
            Wrote::Failed(e) if !overtaken && !discarded => {
                let reason = describe_error(&e);
                log::warn!("scripts: couldn't save {}: {e}", path.display());
                // Keep the text for Retry unless newer text replaced it.
                if self.pending.is_none() {
                    self.pending = Some(text);
                }
                self.debounce = None;
                self.longest = None;
                self.overdue = false;
                self.set_state(SaveState::Failed(reason.clone()), cx);
                cx.emit(AutosaveEvent::Failed(reason));
            }
            // Text still waiting (a ⌘S that failed too) is written now, and
            // says for itself how it went: nothing reads as saved before.
            wrote => {
                if matches!(wrote, Wrote::Done) {
                    // Where the tab has taken another text since (Reload),
                    // that one stays its own.
                    if !overtaken && self.own == own_then {
                        self.own = Some(fsio::fingerprint(text.as_bytes()));
                    }
                    let written = self.path.clone();
                    crate::note_written(&written, cx);
                    // Said at each write, not only when nothing waits: the
                    // owner's "unsaved" is judged by what the file holds.
                    if !overtaken {
                        cx.emit(AutosaveEvent::Wrote(text));
                    }
                }
                if self.pending.is_some() {
                    // Newer text arrived meanwhile: write it unless its
                    // debounce is still running and it isn't overdue.
                    if self.debounce.is_none() || self.overdue {
                        self.start_write(cx);
                    }
                } else if self.debounce.is_none() {
                    self.set_state(SaveState::Saved, cx);
                    cx.emit(AutosaveEvent::Saved);
                }
                // Else typing goes on: the status doesn't change at every
                // write, and the pause that follows says Saved.
            }
        }
    }

    /// The file was renamed (the Scripts view, a tab's Rename) while `text`
    /// was being written to its old path `old`, which the write may have put
    /// back. That copy must not linger as a second script: it moves to the
    /// new path when its text is the one Jnana means the new path to hold
    /// (or nothing is there yet), else it goes (the new path holds newer
    /// text, written since). `Err`: the text meant for the new path couldn't
    /// be moved there.
    fn settle_moved_write(&self, old: &Path, text: &str) -> std::io::Result<()> {
        if !std::fs::read(old).is_ok_and(|bytes| bytes == text.as_bytes()) {
            return Ok(());
        }
        if watch::is_own_contents(&self.path, text.as_bytes()) || !self.path.exists() {
            watch::note_write(&self.path, text.as_bytes());
            return std::fs::rename(old, &self.path);
        }
        if let Err(e) = std::fs::remove_file(old) {
            log::warn!("scripts: couldn't tidy {} after a rename: {e}", old.display());
        }
        Ok(())
    }
}

impl Drop for Autosaver {
    fn drop(&mut self) {
        // Closing a tab must not lose its last edit: the text waiting, else
        // the one in a write that goes with the saver.
        let under_way = self.in_flight.take();
        let Some(text) = self.pending.take().or_else(|| under_way.clone()) else { return };
        let lock = write_lock(&self.path);
        let _held = lock.lock().unwrap_or_else(PoisonError::into_inner);
        self.generation.fetch_add(1, Ordering::SeqCst);
        // Not over another program's text. (The write under way may have
        // landed already.)
        let landed = |found: &[u8]| under_way.as_ref().is_some_and(|older| older.as_bytes() == found);
        if watch::changed_elsewhere(&self.path, self.own, text.as_bytes()).is_some_and(|found| !landed(&found)) {
            log::warn!("scripts: {} changed on disk: not written over on close", self.path.display());
            return;
        }
        watch::note_write(&self.path, text.as_bytes());
        if let Err(e) = fsio::write_atomic(&self.path, text.as_bytes()) {
            log::warn!("scripts: couldn't save {} on close: {e}", self.path.display());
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
    watch::note_write(path, text.as_bytes());
    fsio::write_atomic(path, text.as_bytes()).inspect_err(|_| watch::set_known(path, before))
}

/// Why a file that isn't UTF-8 text is never written over: read as text, its
/// other letters are lost.
pub const NOT_UTF8: &str = "it isn\u{2019}t UTF-8 text";

/// Whether the file at `path` is there and can't be read exactly.
pub fn not_utf8(path: &Path) -> bool {
    std::fs::read(path).is_ok_and(|bytes| std::str::from_utf8(&bytes).is_err())
}

/// The byte order mark some tools start a file with: never part of its text,
/// and written back where it stood.
pub const BOM: char = '\u{feff}';

/// `text` as read from a file, without its byte order mark.
pub fn without_bom(text: &str) -> &str {
    text.strip_prefix(BOM).unwrap_or(text)
}

/// Whether the file at `path` starts with a byte order mark.
pub fn has_bom(path: &Path) -> bool {
    let mut head = [0; 3];
    std::fs::File::open(path).and_then(|mut f| std::io::Read::read_exact(&mut f, &mut head)).is_ok() && head == [0xEF, 0xBB, 0xBF]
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
        saver.update(cx, |s, cx| s.write_through("v3", cx)).unwrap();
        cx.run_until_parked();
        assert_eq!(read(&path), "v3");
        // And the next autosave sees no other program's text.
        saver.update(cx, |s, cx| s.save_now("v4".into(), cx));
        cx.run_until_parked();
        assert_eq!(read(&path), "v4");
    }

    /// A saver dropped while its write is on the way still leaves the newest
    /// text, and two savers on one file never write over each other.
    #[gpui_kit::test]
    fn closing_mid_write_keeps_the_newest_and_twins_do_not_overwrite(cx: &mut TestAppContext) {
        let path = dir().join("daily.sql");
        std::fs::write(&path, "v1").unwrap();
        read_script(&path).unwrap();
        let (a, b) = (cx.new(|_| Autosaver::new(path.clone())), cx.new(|_| Autosaver::new(path.clone())));
        a.update(cx, |s, cx| s.save_now("from a".into(), cx));
        b.update(cx, |s, cx| s.save_now("from b".into(), cx));
        cx.run_until_parked();
        let first = read(&path);
        assert!(first == "from a" || first == "from b");
        let states = (a.read_with(cx, |s, _| s.state().clone()), b.read_with(cx, |s, _| s.state().clone()));
        assert!(states.0 == SaveState::Saved || states.1 == SaveState::Saved);
        // The one that wrote goes on; dropped with a write under way.
        let winner = if first == "from a" { a } else { b };
        winner.update(cx, |s, cx| s.save_now("the last words".into(), cx));
        drop(winner);
        cx.update(|_| {});
        cx.run_until_parked();
        assert_eq!(read(&path), "the last words");
    }

    /// ⌘S during a write, then the tab closes before that write is reported:
    /// the older text isn't written again.
    #[gpui_kit::test]
    fn closing_after_a_save_by_hand_keeps_its_text(cx: &mut TestAppContext) {
        let path = dir().join("daily.sql");
        std::fs::write(&path, "v1").unwrap();
        read_script(&path).unwrap();
        let saver = cx.new(|_| Autosaver::new(path.clone()));
        saver.update(cx, |s, cx| s.save_now("v2".into(), cx));
        saver.update(cx, |s, cx| s.write_through("v3", cx)).unwrap();
        drop(saver);
        cx.update(|_| {});
        cx.run_until_parked();
        assert_eq!(read(&path), "v3");
    }

    /// A write under way that fails, as the ⌘S behind it did, never reads as
    /// saved.
    #[gpui_kit::test]
    fn two_failed_writes_never_read_as_saved(cx: &mut TestAppContext) {
        // A file stands where the folder should be: nothing can be written.
        let blocked = dir().join("not-a-folder");
        std::fs::write(&blocked, "").unwrap();
        let saver = cx.new(|_| Autosaver::new(blocked.join("daily.sql")));
        saver.update(cx, |s, cx| s.save_now("v1".into(), cx));
        assert!(saver.update(cx, |s, cx| s.write_through("v2", cx)).is_err());
        saver.update(cx, |s, cx| s.save_now("v2".into(), cx));
        cx.run_until_parked();
        assert!(matches!(saver.read_with(cx, |s, _| s.state().clone()), SaveState::Failed(_)));
    }

    /// A write that fails after its text was discarded (Reload) leaves
    /// nothing to try again or to write on closing.
    #[gpui_kit::test]
    fn a_discarded_write_that_fails_is_not_kept(cx: &mut TestAppContext) {
        let blocked = dir().join("not-a-folder");
        std::fs::write(&blocked, "").unwrap();
        let saver = cx.new(|_| Autosaver::new(blocked.join("daily.sql")));
        saver.update(cx, |s, cx| s.save_now("v1".into(), cx));
        saver.update(cx, |s, cx| s.discard(cx));
        cx.run_until_parked();
        assert_eq!(saver.read_with(cx, |s, _| s.state().clone()), SaveState::Saved);
    }

    /// F16: the longest wait doesn't cut a letter being composed, and doesn't
    /// wait for it without end.
    #[gpui_kit::test]
    fn f16_the_longest_wait_lets_a_composition_end_but_not_for_ever(cx: &mut TestAppContext) {
        let path = dir().join("daily.sql");
        std::fs::write(&path, "v").unwrap();
        read_script(&path).unwrap();
        let saver = cx.new(|_| Autosaver::new(path.clone()));
        let mut text = String::from("v");
        // Keys 300 ms apart, a composition open all along.
        let mut type_for = |keys: usize, cx: &mut TestAppContext| {
            for _ in 0..keys {
                text.push('x');
                saver.update(cx, |s, cx| {
                    s.set_composing(true);
                    s.schedule(text.clone(), cx);
                });
                cx.executor().advance_clock(Duration::from_millis(300));
                cx.run_until_parked();
            }
        };
        type_for(13, cx);
        assert_eq!(read(&path), "v", "3.9 s: still composing");
        type_for(6, cx);
        assert!(read(&path).len() > 1, "5.7 s: written all the same");
    }

    /// F59: the text written to the old name can't be moved to the new one:
    /// the save failed, and trying again writes it.
    #[gpui_kit::test]
    fn f59_a_write_that_cannot_follow_a_rename_has_failed(cx: &mut TestAppContext) {
        let dir = dir();
        let (old, new) = (dir.join("Query 1.sql"), dir.join("daily.sql"));
        std::fs::write(&old, "v1").unwrap();
        read_script(&old).unwrap();
        let saver = cx.new(|_| Autosaver::new(old.clone()));
        saver.update(cx, |s, cx| s.save_now("v2".into(), cx));
        crate::rename_entry(&old, "daily.sql").unwrap();
        saver.update(cx, |s, cx| s.set_path(new.clone(), cx));
        // Something stands where the text is to go.
        std::fs::remove_file(&new).unwrap();
        std::fs::create_dir(&new).unwrap();
        cx.run_until_parked();
        assert!(matches!(saver.read_with(cx, |s, _| s.state().clone()), SaveState::Failed(_)));
        std::fs::remove_dir(&new).unwrap();
        saver.update(cx, |s, cx| s.retry(cx));
        cx.run_until_parked();
        assert_eq!(read(&new), "v2");
        assert_eq!(saver.read_with(cx, |s, _| s.state().clone()), SaveState::Saved);
    }

    /// A text taken while a write that has landed is not yet recorded stays
    /// the tab's own: the next save asks nothing.
    #[gpui_kit::test]
    fn a_text_taken_during_a_write_stays_the_savers_own(cx: &mut TestAppContext) {
        let path = dir().join("daily.sql");
        std::fs::write(&path, "v1").unwrap();
        read_script(&path).unwrap();
        let saver = cx.new(|_| Autosaver::new(path.clone()));
        saver.update(cx, |s, cx| s.save_now("v2".into(), cx));
        while read(&path) != "v2" {
            assert!(cx.executor().tick(), "the write lands");
        }
        std::fs::write(&path, "v3").unwrap();
        saver.update(cx, |s, cx| {
            s.holds(b"v3");
            s.discard(cx);
        });
        cx.run_until_parked();
        saver.update(cx, |s, cx| s.save_now("v4".into(), cx));
        cx.run_until_parked();
        assert_eq!(read(&path), "v4");
    }

    /// F38: a file moved to the trash while a write to it is on its way
    /// doesn't come back.
    #[gpui_kit::test]
    fn f38_a_write_under_way_never_brings_a_removed_file_back(cx: &mut TestAppContext) {
        let path = dir().join("daily.sql");
        std::fs::write(&path, "v1").unwrap();
        read_script(&path).unwrap();
        let saver = cx.new(|_| Autosaver::new(path.clone()));
        saver.update(cx, |s, cx| s.save_now("v2".into(), cx));
        removing(&path, || std::fs::remove_file(&path)).unwrap();
        cx.run_until_parked();
        assert!(!path.exists());
    }

    /// F42: a folder that hangs holds its own files' writes, not those of
    /// files elsewhere. (The hang is its file's write lock, held by another
    /// thread.)
    #[gpui_kit::test]
    fn f42_a_write_that_hangs_holds_up_no_file_elsewhere(cx: &mut TestAppContext) {
        use std::sync::mpsc::channel;

        let (hung, other) = (dir().join("hung.sql"), dir().join("other.sql"));
        std::fs::write(&hung, "v1").unwrap();
        std::fs::write(&other, "v1").unwrap();
        read_script(&hung).unwrap();
        read_script(&other).unwrap();
        // One write first, so that the file has its lock.
        let first = cx.new(|_| Autosaver::new(hung.clone()));
        first.update(cx, |s, cx| s.save_now("v2".into(), cx));
        cx.run_until_parked();
        let (held, holds) = channel();
        let (release, released) = channel::<()>();
        let stuck = std::thread::spawn({
            let hung = hung.clone();
            move || {
                // An `Err` leaves the file counted as there.
                let _ = removing(&hung, || {
                    held.send(()).unwrap();
                    released.recv().map_err(|_| ())?;
                    Err::<(), ()>(())
                });
            }
        });
        holds.recv().unwrap();
        let saver = cx.new(|_| Autosaver::new(other.clone()));
        saver.update(cx, |s, cx| s.save_now("v2".into(), cx));
        cx.run_until_parked();
        assert_eq!(read(&other), "v2");
        release.send(()).unwrap();
        stuck.join().unwrap();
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
