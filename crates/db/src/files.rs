//! What every saved file is owed: one that couldn't be read whole is never
//! written over before a copy of it stands beside it, what can be read of it
//! is read entry by entry, and what is wrong is kept as facts the window can
//! tell ([`news`]).
//!
//! Not here: what any file holds (its owner reads and writes it), and
//! `connections.json`'s own entries and trouble (`store`), which shares the
//! copy made here.

use std::collections::{BTreeMap, BTreeSet};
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

/// The copies of one damaged file that are kept.
const COPIES: usize = 10;
/// The copies of one newer file that are kept.
const NEWER: usize = 3;

/// The files copied since Jnana started because a save would have dropped
/// fields of theirs.
static COPIED_FOR_FIELDS: parking_lot::Mutex<BTreeSet<PathBuf>> = parking_lot::Mutex::new(BTreeSet::new());

/// Whether `path` is still to be copied for fields a save would drop: once
/// per file per run (a newer Jnana open beside this one writes them again and
/// again).
pub(crate) fn field_copy_due(path: &Path) -> bool {
    !COPIED_FOR_FIELDS.lock().contains(path)
}

pub(crate) fn field_copy_made(path: &Path) {
    COPIED_FOR_FIELDS.lock().insert(path.to_path_buf());
}

/// [`save`] for a JSON file holding a `T`: it is copied first also when it
/// has fields this Jnana doesn't know, which writing it back would drop.
/// That copy is no news: the file was read.
pub fn save_keeping_fields<T: Serialize + DeserializeOwned>(
    path: &Path,
    write: impl FnOnce() -> Result<()>,
) -> Result<()> {
    save(path, |old| serde_json::from_slice::<T>(old).is_ok(), || {
        if field_copy_due(path)
            && let Ok(old) = fs::read(path)
            && serde_json::from_slice::<T>(&old).is_ok()
            && !keeps_every_field::<T>(&old)
        {
            keep_newer(path, &old)?;
            field_copy_made(path);
        }
        write()
    })
}

/// Copies the damaged file, byte for byte and mode 0600, to
/// `<name>-unreadable` beside it (then `-2`, `-3`…); the copy's name. The
/// first copy and the newest others stay, [`COPIES`] in all.
pub fn keep_beside(path: &Path) -> Result<String> {
    let bytes = fs::read(path).with_context(|| cant_keep(path))?;
    keep(path, "unreadable", &bytes, COPIES, true)
}

/// Copies what a newer Jnana wrote, as `bytes` (secrets the keychain holds
/// left blank by the caller), to `<name>-newer`; the newest [`NEWER`] stay.
pub(crate) fn keep_newer(path: &Path, bytes: &[u8]) -> Result<String> {
    keep(path, "newer", bytes, NEWER, false)
}

fn cant_keep(path: &Path) -> String {
    let file = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    format!("the old {file} couldn’t be kept, so it was not replaced")
}

/// A copy of `path` holding `bytes`, numbered after the last one of its
/// `tag`; an identical newest copy serves. A limit never stops a save.
fn keep(path: &Path, tag: &str, bytes: &[u8], limit: usize, keep_first: bool) -> Result<String> {
    let stem = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let kind = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let failed = || cant_keep(path);
    let named = |n: u32| match n {
        1 => format!("{stem}-{tag}{kind}"),
        n => format!("{stem}-{tag}-{n}{kind}"),
    };
    let mut numbers = copy_numbers(path, &format!("{stem}-{tag}"), &kind);
    numbers.sort_unstable();
    let newest = numbers.last().copied();
    if let Some(n) = newest
        && fs::read(path.with_file_name(named(n))).is_ok_and(|kept| kept == bytes)
    {
        return Ok(named(n));
    }
    let number = newest.map_or(1, |n| n.saturating_add(1));
    let name = named(number);
    let copy = path.with_file_name(&name);
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut out = options.open(&copy).with_context(failed)?;
    if let Err(e) = out.write_all(bytes).and_then(|()| out.sync_all()) {
        drop(out);
        let _ = fs::remove_file(&copy);
        return Err(e).with_context(failed);
    }
    // Older copies go, oldest (lowest number) first.
    let over = (numbers.len() + 1).saturating_sub(limit);
    for n in numbers.iter().skip(usize::from(keep_first)).take(over) {
        let _ = fs::remove_file(path.with_file_name(named(*n)));
    }
    Ok(name)
}

/// The numbers of the copies named `first…` beside `path`.
fn copy_numbers(path: &Path, first: &str, kind: &str) -> Vec<u32> {
    let Some(dir) = path.parent() else { return Vec::new() };
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let rest = name.strip_prefix(first)?.strip_suffix(kind)?;
            if rest.is_empty() { Some(1) } else { rest.strip_prefix('-')?.parse().ok() }
        })
        .collect()
}

/// Whether writing back what reads as a `T` from the JSON `bytes` would keep
/// every field name in them: a file a newer Jnana wrote parses here, and a
/// save would drop what it added.
pub fn keeps_every_field<T: Serialize + DeserializeOwned>(bytes: &[u8]) -> bool {
    let Ok(was) = serde_json::from_slice::<Value>(bytes) else { return false };
    let Ok(read) = serde_json::from_value::<T>(was.clone()) else { return false };
    serde_json::to_value(read).is_ok_and(|now| holds_the_names(&now, &was))
}

/// Whether `now` has each field of `was` that says something (a `null`, a
/// `false` or an empty one may be left out as the default).
fn holds_the_names(now: &Value, was: &Value) -> bool {
    match (now, was) {
        (Value::Object(now), Value::Object(was)) => was.iter().all(|(name, value)| match now.get(name) {
            Some(kept) => holds_the_names(kept, value),
            None => match value {
                Value::Null | Value::Bool(false) => true,
                Value::String(s) => s.is_empty(),
                Value::Array(a) => a.is_empty(),
                Value::Object(o) => o.is_empty(),
                _ => false,
            },
        }),
        (Value::Array(now), Value::Array(was)) => now.len() >= was.len() && now.iter().zip(was).all(|(n, w)| holds_the_names(n, w)),
        _ => true,
    }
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
