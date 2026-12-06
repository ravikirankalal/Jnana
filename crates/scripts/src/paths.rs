//! Where scripts live on disk, and the names Jnana gives new files.
//!
//! Everything here is pure path arithmetic (plus an `exists` probe passed in),
//! so it is tested without a file system.

use std::path::{Path, PathBuf};

/// The extension of a script.
pub const SCRIPT_EXTENSION: &str = "sql";

/// The default root of the Jnana folders: `~/Documents/Jnana` (or `~/Jnana`
/// where the system has no documents folder).
pub fn default_root() -> PathBuf {
    dirs::document_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Jnana")
}

/// A name made safe to use as one path component on every platform:
/// separators, reserved characters and control characters become `_`, and
/// leading or trailing spaces and dots are trimmed. Never empty, `.` or `..`.
pub fn file_name_component(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let trimmed = cleaned.trim_matches(|c: char| c == '.' || c.is_whitespace());
    if trimmed.is_empty() { "_".to_string() } else { trimmed.to_string() }
}

/// The connection's Jnana folder: `<root>/<connection name>`.
pub fn jnana_folder_in(root: &Path, connection_name: &str) -> PathBuf {
    root.join(file_name_component(connection_name))
}

/// A table tab's script: `<jnana folder>/<database>/<schema>/<table>.sql`.
/// An empty database or schema adds no folder.
pub fn table_script_path_in(jnana_folder: &Path, database: &str, schema: &str, table: &str) -> PathBuf {
    let mut path = jnana_folder.to_path_buf();
    for part in [database, schema] {
        if !part.trim().is_empty() {
            path.push(file_name_component(part));
        }
    }
    path.push(format!("{}.{SCRIPT_EXTENSION}", file_name_component(table)));
    path
}

/// `<dir>/<title>.sql`, or `<title> (2).sql`, `<title> (3).sql`, … when that
/// name is taken. A title that already ends in `.sql` keeps one extension.
pub fn unique_script_path(dir: &Path, title: &str, exists: impl Fn(&Path) -> bool) -> PathBuf {
    let stem = file_name_component(strip_sql_extension(title));
    unique_path(dir, &stem, Some(SCRIPT_EXTENSION), |n| format!(" ({n})"), exists)
}

/// `<dir>/Query <number>.sql`, or the first `Query M.sql` with M above
/// `number` that is free.
pub fn next_query_path(dir: &Path, number: usize, exists: impl Fn(&Path) -> bool) -> PathBuf {
    (number.max(1)..).map(|n| dir.join(format!("Query {n}.{SCRIPT_EXTENSION}"))).find(|p| !exists(p)).expect("an unused name")
}

/// The copy of `path` that Duplicate creates beside it: `orders copy.sql`,
/// then `orders copy 2.sql`, …
pub fn duplicate_path(path: &Path, exists: impl Fn(&Path) -> bool) -> PathBuf {
    let dir = path.parent().unwrap_or(Path::new(""));
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = path.extension().map(|e| e.to_string_lossy().into_owned());
    let stem = format!("{stem} copy");
    unique_path(dir, &stem, ext.as_deref(), |n| format!(" {n}"), exists)
}

/// A new folder in `dir`: `New folder`, then `New folder 2`, …
pub fn new_folder_path(dir: &Path, exists: impl Fn(&Path) -> bool) -> PathBuf {
    unique_path(dir, "New folder", None, |n| format!(" {n}"), exists)
}

fn unique_path(
    dir: &Path,
    stem: &str,
    ext: Option<&str>,
    suffix: impl Fn(usize) -> String,
    exists: impl Fn(&Path) -> bool,
) -> PathBuf {
    let name = |s: &str| match ext {
        Some(ext) => format!("{s}.{ext}"),
        None => s.to_string(),
    };
    let first = dir.join(name(stem));
    if !exists(&first) {
        return first;
    }
    (2..)
        .map(|n| dir.join(name(&format!("{stem}{}", suffix(n)))))
        .find(|p| !exists(p))
        .expect("an unused name")
}

/// `name` with `.sql` (any case) removed.
pub fn strip_sql_extension(name: &str) -> &str {
    let n = name.len();
    if n > 4 && name.is_char_boundary(n - 4) && name[n - 4..].eq_ignore_ascii_case(".sql") {
        &name[..n - 4]
    } else {
        name
    }
}

/// Whether `path` names a script (`.sql`, any case).
pub fn is_script(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case(SCRIPT_EXTENSION))
}

/// The file name the user typed for a script, with `.sql` added when it has
/// no extension. `None` when it is empty or names a path rather than a file.
pub fn script_file_name(typed: &str) -> Option<String> {
    let name = plain_name(typed)?;
    Some(if Path::new(&name).extension().is_some() { name } else { format!("{name}.{SCRIPT_EXTENSION}") })
}

/// The folder name the user typed, or `None` when it is empty or a path.
pub fn plain_name(typed: &str) -> Option<String> {
    let name = typed.trim();
    let invalid = name.is_empty()
        || name == "."
        || name == ".."
        || name.contains('/')
        || (cfg!(windows) && name.contains(['\\', ':', '*', '?', '"', '<', '>', '|']));
    (!invalid).then(|| name.to_string())
}

/// `path` with the home directory written as `~`, for display.
pub fn display_path(path: &Path) -> String {
    display_path_with_home(path, dirs::home_dir().as_deref())
}

fn display_path_with_home(path: &Path, home: Option<&Path>) -> String {
    if let Some(home) = home
        && let Ok(rest) = path.strip_prefix(home)
    {
        return if rest.as_os_str().is_empty() {
            "~".to_string()
        } else {
            format!("~{}{}", std::path::MAIN_SEPARATOR, rest.display())
        };
    }
    path.display().to_string()
}

/// `text` cut to at most `max` characters by replacing its middle with `…`,
/// so both the start and the end of a path stay readable.
pub fn middle_ellipsis(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max || max < 3 {
        return text.to_string();
    }
    let keep = max - 1;
    let head = keep / 2;
    let tail = keep - head;
    let start: String = text.chars().take(head).collect();
    let end: String = text.chars().skip(count - tail).collect();
    format!("{start}…{end}")
}

/// Whether `a` and `b` name the same place: equal once made absolute and
/// `.`/`..` are resolved, or once both are canonicalized when they exist.
pub fn same_path(a: &Path, b: &Path) -> bool {
    if normalize(a) == normalize(b) {
        return true;
    }
    matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// `path` made absolute against the current directory, with `.` and `..`
/// resolved lexically (symlinks are left alone).
pub fn normalize(path: &Path) -> PathBuf {
    use std::path::Component;
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().map(|d| d.join(path)).unwrap_or_else(|_| path.to_path_buf())
    };
    let mut out = PathBuf::new();
    for part in absolute.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// Whether `path` is `base` or lies inside it.
pub fn is_inside(path: &Path, base: &Path) -> bool {
    normalize(path).starts_with(normalize(base))
}

#[cfg(test)]
mod query_path_tests {
    use super::*;

    #[test]
    fn a_taken_query_number_moves_on_instead_of_doubling_up() {
        let dir = Path::new("/j/Shop");
        let taken = [dir.join("Query 2.sql"), dir.join("Query 3.sql")];
        let exists = |p: &Path| taken.iter().any(|t| t == p);
        assert_eq!(next_query_path(dir, 1, exists), dir.join("Query 1.sql"));
        assert_eq!(next_query_path(dir, 2, exists), dir.join("Query 4.sql"));
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    fn taken(names: &[&str]) -> impl Fn(&Path) -> bool {
        let set: HashSet<PathBuf> = names.iter().map(|n| Path::new("/s").join(n)).collect();
        move |p| set.contains(p)
    }

    #[test]
    fn new_script_names_count_up_on_collision() {
        let dir = Path::new("/s");
        assert_eq!(unique_script_path(dir, "Query 3", taken(&[])), dir.join("Query 3.sql"));
        assert_eq!(unique_script_path(dir, "Query 3", taken(&["Query 3.sql"])), dir.join("Query 3 (2).sql"));
        assert_eq!(
            unique_script_path(dir, "Query 3", taken(&["Query 3.sql", "Query 3 (2).sql"])),
            dir.join("Query 3 (3).sql")
        );
        // A title with the extension keeps one; a slash cannot escape the folder.
        assert_eq!(unique_script_path(dir, "daily.SQL", taken(&[])), dir.join("daily.sql"));
        assert_eq!(unique_script_path(dir, "a/b", taken(&[])), dir.join("a_b.sql"));
    }

    #[test]
    fn duplicates_and_new_folders_count_up() {
        let dir = Path::new("/s");
        assert_eq!(duplicate_path(&dir.join("orders.sql"), taken(&[])), dir.join("orders copy.sql"));
        assert_eq!(duplicate_path(&dir.join("orders.sql"), taken(&["orders copy.sql"])), dir.join("orders copy 2.sql"));
        assert_eq!(new_folder_path(dir, taken(&[])), dir.join("New folder"));
        assert_eq!(new_folder_path(dir, taken(&["New folder", "New folder 2"])), dir.join("New folder 3"));
    }

    #[test]
    fn folders_follow_connection_database_schema_table() {
        let root = Path::new("/home/u/Documents/Jnana");
        let jnana = jnana_folder_in(root, "nfs-prod");
        assert_eq!(jnana, root.join("nfs-prod"));
        assert_eq!(
            table_script_path_in(&jnana, "shop", "public", "orders"),
            root.join("nfs-prod/shop/public/orders.sql")
        );
        // MySQL-style: no schema level; odd names stay one component.
        assert_eq!(table_script_path_in(&jnana, "shop", "", "a/b"), root.join("nfs-prod/shop/a_b.sql"));
        assert_eq!(jnana_folder_in(root, "prod: eu/west"), root.join("prod_ eu_west"));
        assert_eq!(jnana_folder_in(root, ".."), root.join("_"));
        assert_eq!(jnana_folder_in(root, "  "), root.join("_"));
    }

    #[test]
    fn typed_names() {
        assert_eq!(script_file_name("daily").as_deref(), Some("daily.sql"));
        assert_eq!(script_file_name(" daily.sql ").as_deref(), Some("daily.sql"));
        assert_eq!(script_file_name("notes.txt").as_deref(), Some("notes.txt"));
        assert_eq!(script_file_name(""), None);
        assert_eq!(script_file_name("a/b"), None);
        assert_eq!(plain_name(".."), None);
        assert_eq!(strip_sql_extension("x.sql"), "x");
        assert_eq!(strip_sql_extension(".sql"), ".sql");
        assert!(is_script(Path::new("/a/B.SQL")));
        assert!(!is_script(Path::new("/a/b.txt")));
    }

    #[test]
    fn home_is_shown_as_tilde() {
        let home = Path::new("/home/u");
        assert_eq!(display_path_with_home(Path::new("/home/u/Documents/Jnana"), Some(home)), "~/Documents/Jnana");
        assert_eq!(display_path_with_home(home, Some(home)), "~");
        assert_eq!(display_path_with_home(Path::new("/srv/sql"), Some(home)), "/srv/sql");
        assert_eq!(display_path_with_home(Path::new("/home/user2"), Some(home)), "/home/user2");
    }

    #[test]
    fn long_locations_lose_their_middle() {
        assert_eq!(middle_ellipsis("~/repos", 24), "~/repos");
        let cut = middle_ellipsis("/tmp/claude-0/-home-user-Jnana/fa6c49f0/scratchpad", 24);
        assert_eq!(cut.chars().count(), 24);
        assert!(cut.starts_with("/tmp/claude") && cut.ends_with("scratchpad") && cut.contains('…'));
    }

    #[test]
    fn paths_compare_after_normalizing() {
        assert!(same_path(Path::new("/a/b/../c"), Path::new("/a/c/.")));
        assert!(!same_path(Path::new("/a/b"), Path::new("/a/c")));
        assert!(is_inside(Path::new("/a/b/c.sql"), Path::new("/a")));
        assert!(!is_inside(Path::new("/ab/c.sql"), Path::new("/a")));
    }
}
