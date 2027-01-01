//! The one move of the scratch files earlier versions kept (one per
//! connection, in the data folder's `scratch/`) into ordinary scripts, and
//! where each went, so that what names an old file finds the new one. An old
//! file is removed only once its text is in the new one; a file that can't
//! be moved stays as it is and is tried again at the next start.
//!
//! Not here: telling the person (`workspace/scratch_gone.rs`), the scripts
//! folders (`scripts.rs`).

use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use gpui_kit::App;
use jnana_connections::ProfileStore;
use jnana_ui::AppPrefs;
use uuid::Uuid;

/// The folder the scratch files were in, under Jnana's data folder.
const FOLDER: &str = "scratch";
/// In that folder: one `old<TAB>new` line for each file moved.
const MOVED: &str = "moved.txt";

/// Where this installation's scratch files were.
pub fn old_dir(cx: &App) -> PathBuf {
    AppPrefs::global(cx)
        .store()
        .map(|s| s.dir().join(FOLDER))
        .unwrap_or_else(|| std::env::temp_dir().join("jnana").join(FOLDER))
}

/// What a run of [`run`] did.
#[derive(Debug, Default)]
pub struct Outcome {
    /// Files now in their connection's scripts folder.
    pub moved: Vec<PathBuf>,
    /// Files whose connection is gone, now in the scripts folder itself.
    pub unowned: Vec<PathBuf>,
    /// Files left where they were, and why.
    pub failed: Vec<(PathBuf, String)>,
}

/// Moves every scratch file in `dir` that holds text into a script of its
/// own, never over another file; removes the empty ones.
pub fn run(dir: &Path, cx: &mut App) -> Outcome {
    let mut out = Outcome::default();
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return out,
        Err(e) => {
            out.failed.push((dir.to_path_buf(), jnana_ui::io_words(&e).to_string()));
            return out;
        }
    };
    let mut files: Vec<PathBuf> =
        entries.filter_map(Result::ok).map(|e| e.path()).filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "sql")).collect();
    files.sort();
    if files.is_empty() {
        return out;
    }
    // A list that can't be read says nothing about which connections are
    // gone: nothing is moved until it can.
    let unread = AppPrefs::global(cx).store().and_then(|s| s.listed_profiles().err()).map(|e| format!("the connections couldn’t be read ({e:#})"));
    for old in files {
        let text = match std::fs::read(&old) {
            Ok(text) => text,
            Err(e) => {
                out.failed.push((old, jnana_ui::io_words(&e).to_string()));
                continue;
            }
        };
        if text.iter().all(u8::is_ascii_whitespace) {
            if let Err(e) = std::fs::remove_file(&old) {
                log::warn!("couldn’t remove the empty scratch file {}: {e}", old.display());
            }
            continue;
        }
        if let Some(why) = &unread {
            out.failed.push((old, why.clone()));
            continue;
        }
        let (folder, stem, owned) = destination(&old, cx);
        match move_to(&old, &text, &folder, &stem) {
            Ok(new) => {
                log::info!("scratch file {} is now {}", old.display(), new.display());
                if let Some(scripts) = jnana_scripts::Scripts::try_global(cx) {
                    scripts.update(cx, |s, cx| s.use_folder(&new, cx));
                }
                if owned { out.moved.push(new) } else { out.unowned.push(new) }
            }
            Err(e) => {
                log::warn!("couldn’t move the scratch file {}: {e}", old.display());
                out.failed.push((old, jnana_ui::io_words(&e).to_string()));
            }
        }
    }
    out
}

/// The folder and file stem `old` goes to, and whether that is a
/// connection's folder.
fn destination(old: &Path, cx: &App) -> (PathBuf, String, bool) {
    let stem = old.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let root = crate::scripts::jnana_root(cx);
    let Ok(id) = Uuid::parse_str(&stem) else {
        // Kept from a deleted connection: "shop scratch.sql" keeps its name.
        return (root, stem, false);
    };
    let profiles = ProfileStore::global(cx).read(cx);
    // A copy merged away went into another connection.
    let id = profiles.resolve(id);
    match profiles.profile(id) {
        Some(_) => (crate::scripts::jnana_folder(id, cx), "scratch".into(), true),
        None => (root, "scratch".into(), false),
    }
}

/// `<folder>/<stem>.sql`, or `<stem> 2.sql` and on. A file that already holds
/// exactly `text` is the move, made before and not finished.
fn place(folder: &Path, stem: &str, text: &[u8]) -> io::Result<PathBuf> {
    for n in 1.. {
        let name = if n == 1 { format!("{stem}.sql") } else { format!("{stem} {n}.sql") };
        let path = folder.join(name);
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                if let Err(e) = file.write_all(text).and_then(|()| file.sync_all()) {
                    // Made just now, half written.
                    let _ = std::fs::remove_file(&path);
                    return Err(e);
                }
                return Ok(path);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                if std::fs::read(&path).is_ok_and(|there| there == text) {
                    return Ok(path);
                }
            }
            Err(e) => return Err(e),
        }
    }
    unreachable!("the numbers don’t run out")
}

fn move_to(old: &Path, text: &[u8], folder: &Path, stem: &str) -> io::Result<PathBuf> {
    std::fs::create_dir_all(folder)?;
    let new = place(folder, stem, text)?;
    if std::fs::read(&new)? != text {
        return Err(io::Error::other("the new file doesn’t hold the text"));
    }
    record(old, &new)?;
    if let Err(e) = std::fs::remove_file(old) {
        // The text is in both: the next start finds the new one and tries again.
        log::warn!("couldn’t remove the moved scratch file {}: {e}", old.display());
    }
    Ok(new)
}

fn record(old: &Path, new: &Path) -> io::Result<()> {
    let list = old.with_file_name(MOVED);
    let line = format!("{}\t{}\n", old.display(), new.display());
    std::fs::OpenOptions::new().create(true).append(true).open(list)?.write_all(line.as_bytes())
}

/// Where the file a saved session or a recent query calls `path` is now.
pub fn now(path: &Path) -> PathBuf {
    let old_folder = path.parent().and_then(Path::file_name).is_some_and(|n| n == FOLDER);
    if !old_folder || path.exists() {
        return path.to_path_buf();
    }
    let moved = std::fs::read_to_string(path.with_file_name(MOVED)).unwrap_or_default();
    moved
        .lines()
        .rev()
        .filter_map(|line| line.split_once('\t'))
        .find(|(old, _)| Path::new(old) == path)
        .map_or_else(|| path.to_path_buf(), |(_, new)| PathBuf::from(new))
}
