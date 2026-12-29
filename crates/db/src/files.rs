//! What every saved file is owed: one that couldn't be read whole is never
//! written over before a copy of it stands beside it, what can be read of it
//! is read entry by entry, and what is wrong is kept as facts the window can
//! tell ([`news`]).
//!
//! Not here: what any file holds (its owner reads and writes it), and
//! `connections.json`'s own entries and trouble (`store`), which shares the
//! copy made here.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, anyhow};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;

pub use crate::store::FileWhy;

/// What is wrong with one saved file, as far as this run has seen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileNews {
    pub path: PathBuf,
    /// Some of it couldn't be read, and nothing has replaced it yet.
    pub unread: bool,
    /// The copy made of it before it was replaced.
    pub kept: Option<String>,
    /// The last save of it failed.
    pub not_saved: Option<FileWhy>,
}

static NEWS: parking_lot::Mutex<BTreeMap<PathBuf, FileNews>> = parking_lot::Mutex::new(BTreeMap::new());

/// Every saved file something is wrong with.
pub fn news() -> Vec<FileNews> {
    NEWS.lock().values().cloned().collect()
}

/// What is wrong with the file at `path`.
pub fn news_of(path: &Path) -> Option<FileNews> {
    NEWS.lock().get(path).cloned()
}

fn note(path: &Path, change: impl FnOnce(&mut FileNews)) {
    let mut all = NEWS.lock();
    let mut news = all.remove(path).unwrap_or_else(|| FileNews { path: path.to_path_buf(), unread: false, kept: None, not_saved: None });
    change(&mut news);
    if news.unread || news.kept.is_some() || news.not_saved.is_some() {
        all.insert(path.to_path_buf(), news);
    }
}

/// For a file's reader: whether all of it could be read.
pub fn note_read(path: &Path, whole: bool) {
    note(path, |news| news.unread = !whole);
}

/// Writes a file with `write`, after keeping a copy of what is there now if
/// `reads_whole` says not all of it can be read (or it can't be opened).
/// When the copy can't be made, nothing is written.
pub fn save<E: Into<anyhow::Error>>(
    path: &Path,
    reads_whole: impl FnOnce(&[u8]) -> bool,
    write: impl FnOnce() -> std::result::Result<(), E>,
) -> Result<()> {
    let result = (|| -> Result<()> {
        let lost = match fs::read(path) {
            Ok(old) => !reads_whole(&old),
            Err(e) => e.kind() != std::io::ErrorKind::NotFound,
        };
        if lost {
            let copy = keep_beside(path)?;
            note(path, |news| {
                news.kept = Some(copy);
                news.unread = false;
            });
        }
        write().map_err(Into::into)
    })();
    let why = result.as_ref().err().map(FileWhy::of);
    note(path, |news| news.not_saved = why);
    result
}

/// Replaces the file at `path` with `bytes` whole or not at all (mode 0600),
/// for the small files written often and on the window's thread: not synced
/// to the disk, which can hold that thread up.
pub fn replace(path: &Path, bytes: &[u8]) -> Result<()> {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name().and_then(|n| n.to_str())) else {
        return Err(anyhow!("{} is not a file's path", path.display()));
    };
    crate::store::create_private_dir(dir)?;
    let temporary = dir.join(format!(".{name}.{}.tmp", uuid::Uuid::new_v4().simple()));
    let written = (|| -> Result<()> {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let mut out = options.open(&temporary).with_context(|| format!("creating {}", temporary.display()))?;
        out.write_all(bytes)?;
        drop(out);
        fs::rename(&temporary, path).with_context(|| format!("replacing {}", path.display()))
    })();
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written
}

/// Copies the file, byte for byte and mode 0600, to `<name>-unreadable`
/// beside it, under a number no earlier copy has (an identical earlier copy
/// serves); the copy's name.
pub fn keep_beside(path: &Path) -> Result<String> {
    let file = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let stem = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let kind = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let failed = || format!("the old {file} couldn’t be kept, so it was not replaced");
    let bytes = fs::read(path).with_context(failed)?;
    for n in 1..=1000 {
        let name = match n {
            1 => format!("{stem}-unreadable{kind}"),
            n => format!("{stem}-unreadable-{n}{kind}"),
        };
        let copy = path.with_file_name(&name);
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        match options.open(&copy) {
            Ok(mut out) => {
                if let Err(e) = out.write_all(&bytes).and_then(|()| out.sync_all()) {
                    drop(out);
                    let _ = fs::remove_file(&copy);
                    return Err(e).with_context(failed);
                }
                return Ok(name);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                if fs::read(&copy).is_ok_and(|kept| kept == bytes) {
                    return Ok(name);
                }
            }
            Err(e) => return Err(e).with_context(failed),
        }
    }
    Err(anyhow!(failed()))
}

/// What can be read of a JSON file as a `T`, and whether that is all of it;
/// `None` when it is not JSON. A field, list entry or map entry that `T`
/// can't take is left out (a field keeps its default), the rest is kept.
pub fn salvage<T: Serialize + DeserializeOwned + Default>(bytes: &[u8]) -> Option<(T, bool)> {
    let file: Value = serde_json::from_slice(bytes).ok()?;
    if let Ok(whole) = serde_json::from_value::<T>(file.clone()) {
        return Some((whole, true));
    }
    let mut kept = serde_json::to_value(T::default()).ok()?;
    let reads = |v: &Value| serde_json::from_value::<T>(v.clone()).is_ok();
    if let Value::Object(fields) = &file {
        for (key, value) in fields {
            take(&mut kept, "", key, value, &reads);
        }
    }
    Some((serde_json::from_value(kept).unwrap_or_default(), false))
}

/// Puts `value` into the object or list at `at` (under `key` in an object),
/// as much of it as still reads.
fn take(root: &mut Value, at: &str, key: &str, value: &Value, reads: &dyn Fn(&Value) -> bool) {
    let (before, path) = match root.pointer_mut(at) {
        Some(Value::Object(map)) => {
            let before = map.insert(key.to_string(), value.clone());
            (before, format!("{at}/{}", key.replace('~', "~0").replace('/', "~1")))
        }
        Some(Value::Array(items)) => {
            items.push(value.clone());
            (None, format!("{at}/{}", items.len() - 1))
        }
        _ => return,
    };
    if reads(root) {
        return;
    }
    // Not as a whole: piece by piece, into what was there or an empty one.
    let base = match value {
        Value::Object(_) => Some(before.clone().filter(Value::is_object).unwrap_or_else(|| Value::Object(Default::default()))),
        Value::Array(_) => Some(Value::Array(Vec::new())),
        _ => None,
    };
    if let Some(base) = base
        && let Some(slot) = root.pointer_mut(&path)
    {
        *slot = base;
        if reads(root) {
            match value {
                Value::Object(map) => map.iter().for_each(|(k, v)| take(root, &path, k, v, reads)),
                Value::Array(items) => items.iter().for_each(|v| take(root, &path, "", v, reads)),
                _ => {}
            }
            return;
        }
    }
    match root.pointer_mut(at) {
        Some(Value::Object(map)) => match before {
            Some(before) => {
                map.insert(key.to_string(), before);
            }
            None => {
                map.remove(key);
            }
        },
        Some(Value::Array(items)) => {
            items.pop();
        }
        _ => {}
    }
}
