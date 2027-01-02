//! Watching scripts on disk.
//!
//! [`watch`] follows one open file and reports changes made elsewhere. Jnana's
//! own writes are remembered by fingerprint, so they never count as an outside
//! change; what a tab has read is that tab's own knowledge, and quiets no
//! watcher.
//! [`FolderWatcher`] follows the folders the Scripts tree shows.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui_kit::{Context, Task};
use notify::Watcher as _;

use crate::{fsio, paths};

/// How long a burst of file-system events is gathered before acting on it.
const SETTLE: Duration = Duration::from_millis(120);

/// How often a folder that isn't there is looked for.
const FOLDER_RETRY: Duration = Duration::from_secs(1);

type Prints = LazyLock<Mutex<HashMap<PathBuf, u64>>>;

/// The fingerprint of what Jnana last wrote to or read from each file: where
/// a new tab's saver starts.
static KNOWN: Prints = LazyLock::new(Default::default);

/// The fingerprint of what Jnana last wrote to each file: all the watchers
/// stay quiet about.
static WRITTEN: Prints = LazyLock::new(Default::default);

fn known_key(path: &Path) -> PathBuf {
    paths::normalize(path)
}

/// Records that the file at `path` holds `bytes` as Jnana wrote or loaded
/// them.
pub fn note_contents(path: &Path, bytes: &[u8]) {
    if let Ok(mut known) = KNOWN.lock() {
        known.insert(known_key(path), fsio::fingerprint(bytes));
    }
}

/// Records that Jnana writes `bytes` to `path`, so no watcher reports them as
/// an outside change.
pub(crate) fn note_write(path: &Path, bytes: &[u8]) {
    let (key, print) = (known_key(path), fsio::fingerprint(bytes));
    for prints in [&KNOWN, &WRITTEN] {
        if let Ok(mut prints) = prints.lock() {
            prints.insert(key.clone(), print);
        }
    }
}

fn is_written(path: &Path, bytes: &[u8]) -> bool {
    WRITTEN.lock().is_ok_and(|written| written.get(&known_key(path)) == Some(&fsio::fingerprint(bytes)))
}

/// Forgets what was recorded for `path` (the tab closed).
pub fn forget_contents(path: &Path) {
    for prints in [&KNOWN, &WRITTEN] {
        if let Ok(mut prints) = prints.lock() {
            prints.remove(&known_key(path));
        }
    }
}

/// Carries what [`note_contents`] recorded for `from` (or for files under it,
/// when it is a folder) over to `to`: Jnana renamed it, so its contents are
/// still Jnana's own and the watcher of the new path must not report them.
pub fn move_contents(from: &Path, to: &Path) {
    let (from, to) = (known_key(from), known_key(to));
    for prints in [&KNOWN, &WRITTEN] {
        if let Ok(mut prints) = prints.lock() {
            let moved: Vec<(PathBuf, u64)> = prints
                .iter()
                .filter_map(|(path, print)| {
                    let rest = path.strip_prefix(&from).ok()?;
                    Some((if rest.as_os_str().is_empty() { to.clone() } else { to.join(rest) }, *print))
                })
                .collect();
            prints.retain(|path, _| !path.starts_with(&from));
            prints.extend(moved);
        }
    }
}

/// Whether the file's `bytes` are what Jnana itself last wrote or loaded.
pub fn is_own_contents(path: &Path, bytes: &[u8]) -> bool {
    KNOWN.lock().is_ok_and(|known| known.get(&known_key(path)) == Some(&fsio::fingerprint(bytes)))
}

/// The fingerprint [`note_contents`] holds for `path`.
pub(crate) fn known(path: &Path) -> Option<u64> {
    KNOWN.lock().ok()?.get(&known_key(path)).copied()
}

/// Puts back what [`known`] gave, after a write that did not happen.
pub(crate) fn set_known(path: &Path, print: Option<u64>) {
    if let Ok(mut written) = WRITTEN.lock() {
        written.remove(&known_key(path));
    }
    if let Ok(mut known) = KNOWN.lock() {
        match print {
            Some(print) => known.insert(known_key(path), print),
            None => known.remove(&known_key(path)),
        };
    }
}

/// What the file holds, where `text` may not be written over it: something
/// other than `own` (what the writing tab last read or wrote) and than `text`
/// itself. Reads the file; a file gone is no change.
pub(crate) fn changed_elsewhere(path: &Path, own: Option<u64>, text: &[u8]) -> Option<Vec<u8>> {
    let bytes = std::fs::read(path).ok()?;
    // A file that isn't UTF-8 is never written over, whoever read it.
    if std::str::from_utf8(&bytes).is_err() {
        return Some(bytes);
    }
    (bytes != text && Some(fsio::fingerprint(&bytes)) != Some(own?)).then_some(bytes)
}

/// A change to a watched file that Jnana did not make.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiskChange {
    /// The file now holds this text.
    Changed(String),
    /// The file was deleted, renamed or moved away.
    Removed,
}

/// A live watch on one file; dropping it stops watching.
pub struct FileWatch {
    path: PathBuf,
    /// Holds the OS watcher.
    _task: Task<()>,
}

impl FileWatch {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// Watches the file at `path` and calls `on_change` on the entity for each
/// change made outside Jnana: a text Jnana did not write (or one it wrote,
/// put back after another), or the file going away. Editors that save
/// by replacing the file are followed, since the watch is on its folder.
///
/// ```ignore
/// self.watch = Some(jnana_scripts::watch(path, cx, |tab, change, cx| tab.on_disk_change(change, cx)));
/// ```
pub fn watch<T: 'static>(
    path: PathBuf,
    cx: &mut Context<T>,
    on_change: impl Fn(&mut T, DiskChange, &mut Context<T>) + 'static,
) -> FileWatch {
    let (tx, mut rx) = mpsc::unbounded::<()>();
    let name = path.file_name().map(|n| n.to_os_string());
    let dir = path.parent().map(Path::to_path_buf);
    // A new connection's folder is made by its first file's first write: until
    // then there is nothing to watch.
    // Not tried yet where the folder is missing now; it may be there by the
    // time the task runs (the first write makes it).
    let there = dir.as_deref().is_some_and(Path::is_dir);
    let watcher = dir.as_deref().filter(|_| there).and_then(|dir| attach(dir, name.clone(), tx.clone()));
    let file = path.clone();
    let task = cx.spawn(async move |this, cx| {
        let mut watcher = watcher;
        let mut tried = there;
        let mut last: Option<DiskChange> = None;
        loop {
            if watcher.is_none()
                && !tried
                && let Some(dir) = dir.as_deref()
            {
                // Looked for off the window's thread: a hung network folder
                // must not freeze it.
                loop {
                    let look = dir.to_path_buf();
                    if cx.background_executor().spawn(async move { look.is_dir() }).await {
                        break;
                    }
                    cx.background_executor().timer(FOLDER_RETRY).await;
                    if this.upgrade().is_none() {
                        return;
                    }
                }
                watcher = attach(dir, name.clone(), tx.clone());
                tried = true;
                // Look once at what happened before the watch stood.
                let _ = tx.unbounded_send(());
            }
            if rx.next().await.is_none() {
                break;
            }
            cx.background_executor().timer(SETTLE).await;
            while rx.try_recv().is_ok() {}
            let read_path = file.clone();
            let (read, folder_gone) = cx
                .background_executor()
                .spawn(async move {
                    let read = std::fs::read(&read_path);
                    let gone = read.is_err() && read_path.parent().is_some_and(|dir| !dir.is_dir());
                    (read, gone)
                })
                .await;
            // The folder went with the file: watch it again when it is back.
            if folder_gone {
                watcher = None;
                tried = false;
            }
            let mut own = false;
            let change = match read {
                Ok(bytes) => {
                    own = is_written(&file, &bytes);
                    // Jnana's own write, unless this watcher has said
                    // something else since: the file put back to it (a stash
                    // popped, a file back after it went) is then a change.
                    if own && last.is_none() {
                        continue;
                    }
                    DiskChange::Changed(String::from_utf8_lossy(&bytes).into_owned())
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => DiskChange::Removed,
                Err(e) => {
                    log::warn!("scripts: can't read {}: {e}", file.display());
                    continue;
                }
            };
            let said = last.as_ref() == Some(&change);
            // Back at Jnana's own text: quiet again for its writes.
            last = (!own).then(|| change.clone());
            if said {
                continue;
            }
            if this.update(cx, |this, cx| on_change(this, change, cx)).is_err() {
                break;
            }
        }
    });
    FileWatch { path, _task: task }
}

/// Watches `dir` for the entry called `name`.
fn attach(dir: &Path, name: Option<std::ffi::OsString>, tx: mpsc::UnboundedSender<()>) -> Option<notify::RecommendedWatcher> {
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        if let Ok(event) = event
            // Reading a file is no change to it. Linux reports every open, the
            // watcher's own read too: it would wake itself without end, and
            // read at any moment, between a write being noted and made.
            && !matches!(event.kind, notify::EventKind::Access(_))
            && event.paths.iter().any(|p| p.file_name() == name.as_deref())
        {
            let _ = tx.unbounded_send(());
        }
    })
    .map_err(|e| log::warn!("scripts: can't watch {}: {e}", dir.display()))
    .ok()?;
    watcher
        .watch(dir, notify::RecursiveMode::NonRecursive)
        .map_err(|e| log::warn!("scripts: can't watch {}: {e}", dir.display()))
        .ok()?;
    Some(watcher)
}

/// Follows a set of folders (not their subfolders) and reports which of them
/// changed, a burst at a time.
pub(crate) struct FolderWatcher {
    watcher: Option<notify::RecommendedWatcher>,
    watched: HashSet<PathBuf>,
    _task: Task<()>,
}

impl FolderWatcher {
    pub fn new<T: 'static>(
        cx: &mut Context<T>,
        on_change: impl Fn(&mut T, HashSet<PathBuf>, &mut Context<T>) + 'static,
    ) -> Self {
        let (tx, mut rx) = mpsc::unbounded::<PathBuf>();
        let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            let Ok(event) = event else { return };
            if matches!(event.kind, notify::EventKind::Access(_)) {
                return;
            }
            for path in event.paths {
                // The folder holding the entry changed; so did the entry when
                // it is a watched folder itself (removed or renamed).
                if let Some(parent) = path.parent() {
                    let _ = tx.unbounded_send(parent.to_path_buf());
                }
                let _ = tx.unbounded_send(path);
            }
        })
        .map_err(|e| log::warn!("scripts: no folder watcher: {e}"))
        .ok();
        let task = cx.spawn(async move |this, cx| {
            while let Some(first) = rx.next().await {
                cx.background_executor().timer(SETTLE * 2).await;
                let mut changed = HashSet::from([first]);
                while let Ok(path) = rx.try_recv() {
                    changed.insert(path);
                }
                if this.update(cx, |this, cx| on_change(this, changed, cx)).is_err() {
                    break;
                }
            }
        });
        Self { watcher, watched: HashSet::new(), _task: task }
    }

    /// Watches exactly `folders` (those that exist), adding and dropping
    /// watches as needed.
    pub fn set_folders(&mut self, folders: &HashSet<PathBuf>) {
        let Some(watcher) = self.watcher.as_mut() else { return };
        self.watched.retain(|dir| {
            let keep = folders.contains(dir);
            if !keep {
                let _ = watcher.unwatch(dir);
            }
            keep
        });
        for dir in folders {
            if !self.watched.contains(dir)
                && dir.is_dir()
                && watcher.watch(dir, notify::RecursiveMode::NonRecursive).is_ok()
            {
                self.watched.insert(dir.clone());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui_kit::test]
    fn a_folder_made_later_is_watched(cx: &mut gpui_kit::TestAppContext) {
        use std::{cell::RefCell, rc::Rc};

        use gpui_kit::AppContext as _;

        struct Tab;
        // The OS watcher has its own thread.
        cx.executor().allow_parking();
        // The folder made before the watch's task first runs (the first
        // write's own step), and after it.
        for made_at_once in [true, false] {
            let dir = std::env::temp_dir().join(format!("jnana-watch-{}", uuid::Uuid::new_v4()));
            let path = dir.join("Query 1.sql");
            let seen: Rc<RefCell<Vec<DiskChange>>> = Rc::default();
            let tab = cx.new(|_| Tab);
            let heard = seen.clone();
            let file = path.clone();
            let _watch = tab.update(cx, |_, cx| watch(file, cx, move |_, change, _| heard.borrow_mut().push(change)));
            if !made_at_once {
                cx.run_until_parked();
            }
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(&path, "select 2;").unwrap();
            for _ in 0..2 {
                cx.run_until_parked();
                cx.executor().advance_clock(FOLDER_RETRY);
            }
            cx.run_until_parked();
            assert_eq!(*seen.borrow(), [DiskChange::Changed("select 2;".into())], "made at once: {made_at_once}");
        }
    }

    #[test]
    fn own_contents_are_recognised_by_fingerprint() {
        let path = Path::new("/tmp/jnana-scripts-known/a.sql");
        note_contents(path, b"SELECT 1;");
        assert!(is_own_contents(path, b"SELECT 1;"));
        assert!(is_own_contents(Path::new("/tmp/jnana-scripts-known/./a.sql"), b"SELECT 1;"));
        assert!(!is_own_contents(path, b"SELECT 2;"));
        forget_contents(path);
        assert!(!is_own_contents(path, b"SELECT 1;"));
    }

    #[test]
    fn a_rename_carries_what_jnana_knows_of_its_files() {
        let (dir, renamed) = (Path::new("/tmp/jnana-scripts-move/recon"), Path::new("/tmp/jnana-scripts-move/reconcile"));
        note_contents(&dir.join("a.sql"), b"SELECT 1;");
        note_contents(Path::new("/tmp/jnana-scripts-move/reconx.sql"), b"SELECT 2;");
        move_contents(dir, renamed);
        assert!(is_own_contents(&renamed.join("a.sql"), b"SELECT 1;"));
        assert!(!is_own_contents(&dir.join("a.sql"), b"SELECT 1;"));
        assert!(is_own_contents(Path::new("/tmp/jnana-scripts-move/reconx.sql"), b"SELECT 2;"), "a sibling stays");
        move_contents(&renamed.join("a.sql"), &renamed.join("b.sql"));
        assert!(is_own_contents(&renamed.join("b.sql"), b"SELECT 1;"));
    }
}
