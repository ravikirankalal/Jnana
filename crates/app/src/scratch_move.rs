//! The one move of the scratch files earlier versions kept (one per
//! connection, in the data folder's `scratch/`) into ordinary scripts, and
//! where each went, so that what names an old file finds the new one. An old
//! file is first renamed aside (`<name>.moving`), so that what an older Jnana
//! still running saves meanwhile makes a new file, and is removed only once
//! its text is in the new one; a file that can't be moved is put back and is
//! tried again at the next start.
//!
//! Not here: starting it and telling the person (`workspace/scratch_gone.rs`),
//! the scripts folders (`scripts.rs`).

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
/// In that folder: held while a copy of Jnana moves, so two don't at once.
const LOCK: &str = "move.lock";
/// Added to a file's name while it is being moved.
const ASIDE: &str = ".moving";

/// Where this installation's scratch files were.
pub fn old_dir(cx: &App) -> PathBuf {
    AppPrefs::global(cx)
        .store()
        .map(|s| s.dir().join(FOLDER))
        .unwrap_or_else(|| std::env::temp_dir().join("jnana").join(FOLDER))
}

/// What a move did.
#[derive(Debug, Default)]
pub struct Outcome {
    /// Files now in their connection's scripts folder.
    pub moved: Vec<PathBuf>,
    /// Files whose connection is gone, now in the scripts folder itself.
    pub unowned: Vec<PathBuf>,
    /// What was left where it was (named as the person knows it), and why.
    pub failed: Vec<(String, String)>,
}

/// A move ready to run away from the window's thread.
pub struct Job {
    dir: PathBuf,
    files: Vec<Planned>,
    /// Why no text may be moved this time.
    unread: Option<String>,
    out: Outcome,
}

/// One old file and where its text goes.
struct Planned {
    old: PathBuf,
    folder: PathBuf,
    stem: String,
    owned: bool,
    /// What the person knows it by.
    named: String,
}

/// The move `dir` calls for; `None` when there is nothing in it to move.
/// Reads only what Jnana knows and lists its own data folder: the scripts
/// folder is first touched by [`Job::run`].
pub fn job(dir: &Path, cx: &App) -> Option<Job> {
    let mut job = Job { dir: dir.to_path_buf(), files: Vec::new(), unread: None, out: Outcome::default() };
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
        Err(e) => {
            job.out.failed.push(("The old scratch folder".into(), jnana_ui::io_words(&e).to_string()));
            return Some(job);
        }
    };
    let mut files: Vec<PathBuf> = entries.filter_map(Result::ok).map(|e| e.path()).filter(|p| p.is_file()).filter_map(original).collect();
    files.sort();
    files.dedup();
    if files.is_empty() {
        return None;
    }
    // A list that can't be read says nothing about which connections are
    // gone: nothing is moved until it can.
    job.unread = AppPrefs::global(cx).store().and_then(|s| s.listed_profiles().err()).map(|e| format!("the connections couldn’t be read ({e:#})"));
    job.files = files.into_iter().map(|old| destination(old, cx)).collect();
    Some(job)
}

/// The scratch file `path` is, or was renamed from.
fn original(path: PathBuf) -> Option<PathBuf> {
    let name = path.file_name()?.to_str()?;
    let name = name.strip_suffix(ASIDE).unwrap_or(name);
    let original = path.with_file_name(name);
    original.extension().is_some_and(|x| x == "sql").then_some(original)
}

fn aside(old: &Path) -> PathBuf {
    let mut name = old.as_os_str().to_owned();
    name.push(ASIDE);
    PathBuf::from(name)
}

impl Job {
    /// Moves every scratch file that holds text into a script of its own,
    /// never over another file; removes the empty ones. A file another copy
    /// of Jnana already took is left alone, and said nothing of.
    pub fn run(mut self) -> Outcome {
        if self.files.is_empty() {
            return self.out;
        }
        // Held until the end; without it (a file system with no locks) the
        // rename below still keeps a file from being taken twice.
        let _lock = std::fs::File::create(self.dir.join(LOCK))
            .and_then(|file| file.lock().map(|()| file))
            .inspect_err(|e| log::warn!("couldn’t lock the scratch folder: {e}"))
            .ok();
        for file in &self.files {
            let aside = aside(&file.old);
            // What a start that was cut short had taken comes first: it is
            // the older text.
            if aside.exists() && !carry(file, &aside, self.unread.as_deref(), &mut self.out) {
                continue;
            }
            match std::fs::rename(&file.old, &aside) {
                Ok(()) => {
                    carry(file, &aside, self.unread.as_deref(), &mut self.out);
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => self.out.failed.push((file.named.clone(), jnana_ui::io_words(&e).to_string())),
            }
        }
        self.out
    }
}

/// Puts the text of `aside` where `file` goes. False when it had to be kept.
fn carry(file: &Planned, aside: &Path, unread: Option<&str>, out: &mut Outcome) -> bool {
    let text = match std::fs::read(aside) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return true,
        Err(e) => return keep(file, aside, jnana_ui::io_words(&e).to_string(), out),
    };
    if text.iter().all(u8::is_ascii_whitespace) {
        if let Err(e) = std::fs::remove_file(aside) {
            log::warn!("couldn’t remove the empty scratch file {}: {e}", aside.display());
        }
        return true;
    }
    if let Some(why) = unread {
        return keep(file, aside, why.to_string(), out);
    }
    match move_to(file, aside, &text) {
        Ok(new) => {
            log::info!("scratch file {} is now {}", file.old.display(), new.display());
            if file.owned { out.moved.push(new) } else { out.unowned.push(new) }
            true
        }
        Err(e) => {
            log::warn!("couldn’t move the scratch file {}: {e}", file.old.display());
            keep(file, aside, jnana_ui::io_words(&e).to_string(), out)
        }
    }
}

/// Gives a file that can't be moved its name back, never over a newer one,
/// and notes why.
fn keep(file: &Planned, aside: &Path, why: String, out: &mut Outcome) -> bool {
    match std::fs::hard_link(aside, &file.old) {
        Ok(()) => {
            let _ = std::fs::remove_file(aside);
        }
        // It stays aside; the next start takes it from there.
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        // No links on this file system.
        Err(_) if !file.old.exists() => {
            let _ = std::fs::rename(aside, &file.old);
        }
        Err(_) => {}
    }
    out.failed.push((file.named.clone(), why));
    false
}

/// The folder and file stem `old` goes to, and whether that is a
/// connection's folder.
fn destination(old: PathBuf, cx: &App) -> Planned {
    let stem = old.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let root = crate::scripts::jnana_root(cx);
    let Ok(id) = Uuid::parse_str(&stem) else {
        // Kept from a deleted connection: "shop scratch.sql" keeps its name.
        let named = format!("“{stem}”");
        return Planned { old, folder: root, stem, owned: false, named };
    };
    let profiles = ProfileStore::global(cx).read(cx);
    // A copy merged away went into another connection.
    let id = profiles.resolve(id);
    let (folder, owned, named) = match profiles.profile(id) {
        Some(p) => (crate::scripts::jnana_folder(id, cx), true, format!("The scratch text of {}", p.display_name())),
        None => (root, false, "The scratch text of a connection no longer here".to_string()),
    };
    Planned { old, folder, stem: "scratch".into(), owned, named }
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

fn move_to(file: &Planned, aside: &Path, text: &[u8]) -> io::Result<PathBuf> {
    std::fs::create_dir_all(&file.folder)?;
    let new = place(&file.folder, &file.stem, text)?;
    if std::fs::read(&new)? != text {
        return Err(io::Error::other("the new file doesn’t hold the text"));
    }
    record(&file.old, &new)?;
    if let Err(e) = std::fs::remove_file(aside) {
        // The text is in both: the next start finds the new one and tries again.
        log::warn!("couldn’t remove the moved scratch file {}: {e}", aside.display());
    }
    Ok(new)
}

fn record(old: &Path, new: &Path) -> io::Result<()> {
    let list = old.with_file_name(MOVED);
    let line = format!("{}\t{}\n", old.display(), new.display());
    std::fs::OpenOptions::new().create(true).append(true).open(list)?.write_all(line.as_bytes())
}

/// Whether `path` names a file of the old scratch folder.
pub fn is_old(path: &Path) -> bool {
    path.parent().and_then(Path::file_name).is_some_and(|n| n == FOLDER)
}

/// Every move `dir` has a note of, oldest first: the old file and the new.
pub fn moved(dir: &Path) -> Vec<(PathBuf, PathBuf)> {
    let list = std::fs::read_to_string(dir.join(MOVED)).unwrap_or_default();
    list.lines().filter_map(|line| line.split_once('\t')).map(|(old, new)| (PathBuf::from(old), PathBuf::from(new))).collect()
}

/// Where the file a saved session or a recent query calls `path` is now.
pub fn now(path: &Path) -> PathBuf {
    if !is_old(path) || path.exists() {
        return path.to_path_buf();
    }
    let dir = path.parent().unwrap_or(path);
    moved(dir).into_iter().rev().find(|(old, _)| old == path).map_or_else(|| path.to_path_buf(), |(_, new)| new)
}
