//! Reading script folders from disk: one folder's listing for the tree, and a
//! bounded recursive search for the filter. Both skip hidden entries and give
//! up on folders too large to list.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};

use crate::header::{ScriptHeader, parse_header};
use crate::{fsio, paths};

/// Entries in one folder beyond which it is not listed.
pub const MAX_FOLDER_ENTRIES: usize = 2_000;
/// Scripts the filter's recursive search collects per folder at most.
pub const MAX_SEARCH_FILES: usize = 5_000;
/// Folder levels the filter's recursive search descends at most.
pub const MAX_SEARCH_DEPTH: usize = 8;
/// Bytes read from a script to recognise a table tab's header.
const HEADER_BYTES: usize = 1_024;

/// Folders never listed: they hold build output or dependencies, not scripts.
const SKIPPED_FOLDERS: &[&str] = &["node_modules", "target", "__pycache__"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryKind {
    Folder,
    Script,
    /// A table tab's script; the header says which table.
    TableScript(ScriptHeader),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub kind: EntryKind,
}

impl Entry {
    pub fn is_folder(&self) -> bool {
        self.kind == EntryKind::Folder
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Listing {
    /// Folders first, then scripts, each in natural name order.
    Entries(Vec<Entry>),
    /// The folder does not exist (yet).
    Missing,
    TooLarge,
    Failed(String),
}

/// Whether the tree shows an entry with this name at all.
pub fn is_listed_name(name: &str) -> bool {
    !name.starts_with('.') && !fsio::is_temp_name(name)
}

/// The folders and scripts directly in `dir`.
pub fn list_folder(dir: &Path) -> Listing {
    let read = match std::fs::read_dir(dir) {
        Ok(read) => read,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Listing::Missing,
        Err(e) => return Listing::Failed(e.to_string()),
    };
    let mut entries = Vec::new();
    for (seen, item) in read.enumerate() {
        if seen >= MAX_FOLDER_ENTRIES {
            return Listing::TooLarge;
        }
        let Ok(item) = item else { continue };
        let name = item.file_name().to_string_lossy().into_owned();
        if !is_listed_name(&name) {
            continue;
        }
        let path = item.path();
        // Follows symlinks, so a linked folder or script shows as what it is.
        let Ok(meta) = std::fs::metadata(&path) else { continue };
        if meta.is_dir() {
            if !SKIPPED_FOLDERS.contains(&name.as_str()) {
                entries.push(Entry { path, name, kind: EntryKind::Folder });
            }
        } else if paths::is_script(&path) {
            let kind = script_kind(&path);
            entries.push(Entry { path, name, kind });
        }
    }
    entries.sort_by(compare_entries);
    Listing::Entries(entries)
}

/// The scripts under `root`, at most [`MAX_SEARCH_DEPTH`] levels down and
/// [`MAX_SEARCH_FILES`] in all, for the filter. Folders too large to list
/// are skipped.
pub fn search_scripts(root: &Path) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let Listing::Entries(entries) = list_folder(&dir) else { continue };
        for entry in entries.into_iter().rev() {
            if entry.is_folder() {
                if depth < MAX_SEARCH_DEPTH {
                    stack.push((entry.path, depth + 1));
                }
            } else {
                out.push(entry);
                if out.len() >= MAX_SEARCH_FILES {
                    return out;
                }
            }
        }
    }
    out.sort_by(|a, b| natural_cmp(&a.name, &b.name).then_with(|| a.path.cmp(&b.path)));
    out
}

/// A script's kind, from its first line.
pub fn script_kind(path: &Path) -> EntryKind {
    match fsio::read_head(path, HEADER_BYTES).ok().as_deref().and_then(parse_header) {
        Some((header, _)) => EntryKind::TableScript(header),
        None => EntryKind::Script,
    }
}

fn compare_entries(a: &Entry, b: &Entry) -> Ordering {
    b.is_folder().cmp(&a.is_folder()).then_with(|| natural_cmp(&a.name, &b.name))
}

/// Case-insensitive order in which digit runs compare by value, so
/// `Query 2.sql` comes before `Query 10.sql`.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut a_chars, mut b_chars) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a_chars.peek().copied(), b_chars.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let (dx, dy) = (take_digits(&mut a_chars), take_digits(&mut b_chars));
                let (tx, ty) = (dx.trim_start_matches('0'), dy.trim_start_matches('0'));
                let ord = tx.len().cmp(&ty.len()).then_with(|| tx.cmp(ty));
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            (Some(x), Some(y)) => {
                let ord = x.to_lowercase().cmp(y.to_lowercase());
                if ord != Ordering::Equal {
                    return ord;
                }
                a_chars.next();
                b_chars.next();
            }
        }
    }
}

fn take_digits(chars: &mut std::iter::Peekable<std::str::Chars<'_>>) -> String {
    let mut digits = String::new();
    while let Some(c) = chars.next_if(char::is_ascii_digit) {
        digits.push(c);
    }
    digits
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[test]
    fn natural_order() {
        let mut names = vec!["Query 10.sql", "query 2.sql", "Query 1.sql", "b.sql", "A.sql"];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(names, ["A.sql", "b.sql", "Query 1.sql", "query 2.sql", "Query 10.sql"]);
    }

    #[test]
    fn lists_folders_then_scripts_and_skips_hidden() {
        let dir = std::env::temp_dir().join(format!("jnana-scripts-scan-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(dir.join("shop/public")).unwrap();
        fs::create_dir_all(dir.join(".git")).unwrap();
        fs::create_dir_all(dir.join("node_modules")).unwrap();
        fs::write(dir.join("b.sql"), "SELECT 1;").unwrap();
        fs::write(dir.join("a.SQL"), "SELECT 1;").unwrap();
        fs::write(dir.join("notes.txt"), "").unwrap();
        fs::write(dir.join(".hidden.sql"), "").unwrap();
        fs::write(
            dir.join("shop/public/orders.sql"),
            "-- jnana: table-tab connection=c database=shop table=public.orders\nSELECT 1;",
        )
        .unwrap();

        let Listing::Entries(entries) = list_folder(&dir) else { panic!("listed") };
        let names: Vec<_> = entries.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["shop", "a.SQL", "b.sql"]);
        let Listing::Entries(inner) = list_folder(&dir.join("shop/public")) else { panic!() };
        assert!(matches!(&inner[0].kind, EntryKind::TableScript(h) if h.table == "public.orders"));

        let found: Vec<_> = search_scripts(&dir).into_iter().map(|e| e.name).collect();
        assert_eq!(found, ["a.SQL", "b.sql", "orders.sql"]);

        assert_eq!(list_folder(&dir.join("nope")), Listing::Missing);
        let _ = fs::remove_dir_all(&dir);
    }
}
