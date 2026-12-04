//! Each connection's scratch file: one per connection, in Jnana's data
//! folder, made on first use and kept between sessions. It is named by the
//! connection's id, so renaming the connection keeps it; its tab and the
//! palette call it "<connection> scratch", after the connection's name now.

use std::io;
use std::path::{Path, PathBuf};

use gpui_kit::{App, Global};
use jnana_ui::AppPrefs;
use uuid::Uuid;

/// Where the scratch files are.
struct ScratchDir(PathBuf);

impl Global for ScratchDir {}

/// The folder under Jnana's data folder.
const FOLDER: &str = "scratch";

pub(crate) fn init(cx: &mut App) {
    let dir = AppPrefs::global(cx)
        .store()
        .map(|s| s.dir().join(FOLDER))
        .unwrap_or_else(|| std::env::temp_dir().join("jnana").join(FOLDER));
    cx.set_global(ScratchDir(dir));
}

/// Puts the scratch files in `dir` (tests: a folder of each test's own).
pub fn set_dir(dir: PathBuf, cx: &mut App) {
    cx.set_global(ScratchDir(dir));
}

pub fn dir(cx: &App) -> PathBuf {
    cx.try_global::<ScratchDir>().map(|d| d.0.clone()).unwrap_or_else(|| std::env::temp_dir().join("jnana").join(FOLDER))
}

/// The scratch file of `connection`, made or not.
pub fn path(connection: Uuid, cx: &App) -> PathBuf {
    dir(cx).join(format!("{connection}.sql"))
}

/// The scratch file of `connection`, made empty when it isn't there yet.
pub fn ensure(connection: Uuid, cx: &App) -> io::Result<PathBuf> {
    let path = path(connection, cx);
    if !path.is_file() {
        std::fs::create_dir_all(dir(cx))?;
        std::fs::OpenOptions::new().create(true).append(true).open(&path)?;
    }
    Ok(path)
}

/// What a scratch file is called: "shop scratch".
pub fn title(connection_name: &str) -> String {
    format!("{connection_name} scratch")
}

/// The connection whose scratch file `path` is.
pub fn connection_of(path: &Path, cx: &App) -> Option<Uuid> {
    connection_in(path, &dir(cx))
}

fn connection_in(path: &Path, dir: &Path) -> Option<Uuid> {
    if path.parent()? != dir || path.extension()? != "sql" {
        return None;
    }
    Uuid::parse_str(path.file_stem()?.to_str()?).ok()
}

/// One scratch file on disk.
#[derive(Clone, Debug, PartialEq)]
pub struct ScratchFile {
    pub path: PathBuf,
    /// Its connection; `None` for one kept when its connection was deleted
    /// (named "shop scratch.sql" then).
    pub connection: Option<Uuid>,
    /// Last written (unix seconds).
    pub modified: Option<i64>,
}

impl ScratchFile {
    /// A kept file's name ("shop scratch"); a live one is named after its
    /// connection by the caller.
    pub fn kept_title(&self) -> String {
        self.path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
    }
}

/// Every scratch file there is, its connection's or kept.
pub fn list(cx: &App) -> Vec<ScratchFile> {
    let dir = dir(cx);
    let Ok(entries) = std::fs::read_dir(&dir) else { return Vec::new() };
    entries
        .filter_map(Result::ok)
        .filter(|e| e.path().extension().is_some_and(|x| x == "sql"))
        .map(|e| {
            let path = e.path();
            let modified = e
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64);
            ScratchFile { connection: connection_in(&path, &dir), path, modified }
        })
        .collect()
}

/// What happens to a deleted connection's scratch file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnDelete {
    /// Kept, renamed after the connection ("shop scratch.sql"): still in `/`.
    Keep,
    Remove,
}

/// Keeps or removes the scratch file of the deleted connection `connection`
/// (`name` is what it was called). No file is fine.
pub fn on_delete(connection: Uuid, name: &str, what: OnDelete, cx: &App) -> io::Result<()> {
    let from = path(connection, cx);
    if !from.is_file() {
        return Ok(());
    }
    match what {
        OnDelete::Remove => std::fs::remove_file(from),
        OnDelete::Keep => std::fs::rename(&from, free_name(&dir(cx), &title(name))),
    }
}

/// `<stem>.sql` in `dir`, or `<stem> 2.sql` and on when taken.
fn free_name(dir: &Path, stem: &str) -> PathBuf {
    let stem = stem.replace(['/', '\\'], "-");
    let mut candidate = dir.join(format!("{stem}.sql"));
    let mut n = 2;
    while candidate.exists() {
        candidate = dir.join(format!("{stem} {n}.sql"));
        n += 1;
    }
    candidate
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scratch_file_is_named_by_its_connection() {
        let dir = Path::new("data").join(FOLDER);
        let id = Uuid::new_v4();
        assert_eq!(connection_in(&dir.join(format!("{id}.sql")), &dir), Some(id));
        assert_eq!(connection_in(&dir.join("orders.sql"), &dir), None);
        assert_eq!(connection_in(&dir.join(format!("{id}.txt")), &dir), None);
        assert_eq!(connection_in(&Path::new("elsewhere").join(format!("{id}.sql")), &dir), None);
        assert_eq!(title("shop"), "shop scratch");
    }

    #[test]
    fn a_kept_scratch_file_gets_a_free_name() {
        let dir = std::env::temp_dir().join(format!("jnana-scratch-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(free_name(&dir, "shop scratch"), dir.join("shop scratch.sql"));
        std::fs::write(dir.join("shop scratch.sql"), "").unwrap();
        assert_eq!(free_name(&dir, "shop scratch"), dir.join("shop scratch 2.sql"));
        assert_eq!(free_name(&dir, "a/b scratch"), dir.join("a-b scratch.sql"));
        let kept = ScratchFile { path: dir.join("shop scratch.sql"), connection: None, modified: None };
        assert_eq!(kept.kept_title(), "shop scratch");
        std::fs::remove_dir_all(&dir).ok();
    }
}
