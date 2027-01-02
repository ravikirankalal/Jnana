//! The file side of the clients' file commands (decisions 10 and 11): the
//! console parses them, the terminal reads and writes the files here. Only
//! files: nothing here starts a program.

use std::io::Write as _;
use std::path::{Path, PathBuf};

/// Where a typed path points: absolute as typed; `~/` from the home folder;
/// relative from the folder of the file being run (`base`), else the
/// terminal's working folder (`cwd`).
pub fn resolve(path: &Path, base: Option<&Path>, cwd: &Path) -> PathBuf {
    if let Ok(rest) = path.strip_prefix("~")
        && let Some(home) = std::env::var_os("HOME")
    {
        return PathBuf::from(home).join(rest);
    }
    if path.is_absolute() {
        return path.to_path_buf();
    }
    base.unwrap_or(cwd).join(path)
}

/// A script file's text, for `\i`, `source`, `@`.
pub fn read_text(path: &Path) -> std::io::Result<String> {
    let text = std::fs::read_to_string(path)?;
    // A byte order mark is no part of the first statement.
    Ok(text.strip_prefix('\u{feff}').map(str::to_string).unwrap_or(text))
}

/// Writes `text` to `path`, replacing it (`\w`, `SAVE`).
pub fn write_text(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, text)
}

/// An export's file (`\copy … to`, an agent's export), written as the rows
/// come: beside `path`, and renamed over it by [`PartFile::keep`]. Dropped
/// before that it takes its part with it, so a write that fails leaves what
/// was there, never a part that looks whole.
pub struct PartFile {
    path: PathBuf,
    /// `None`: a device or a pipe, written to directly; or already kept.
    part: Option<PathBuf>,
}

impl PartFile {
    pub fn new(path: &Path) -> Self {
        if std::fs::metadata(path).is_ok_and(|m| !m.is_file() && !m.is_dir()) {
            return Self { path: path.to_path_buf(), part: None };
        }
        let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let part = path.with_file_name(format!(".{name}.{}.part", uuid::Uuid::new_v4().simple()));
        Self { path, part: Some(part) }
    }

    /// The file to write to, made or emptied.
    pub fn open(&self) -> std::io::Result<std::fs::File> {
        let to = self.part.as_ref().unwrap_or(&self.path);
        if let Some(dir) = to.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::File::create(to)
    }

    /// What was written is the file now.
    pub fn keep(mut self) -> std::io::Result<()> {
        if let Some(part) = &self.part {
            std::fs::rename(part, &self.path)?;
            self.part = None;
        }
        Ok(())
    }
}

impl Drop for PartFile {
    fn drop(&mut self) {
        if let Some(part) = &self.part {
            let _ = std::fs::remove_file(part);
        }
    }
}

/// Where `\copy … to` writes: a file, or the block itself (`to stdout`).
pub enum CopyTo {
    File(std::fs::File),
    Block(Vec<u8>),
}

impl std::io::Write for CopyTo {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        match self {
            Self::File(f) => f.write(bytes),
            Self::Block(b) => b.write(bytes),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Self::File(f) => f.flush(),
            Self::Block(_) => Ok(()),
        }
    }
}

/// Starts an output file for `\o`, `tee`, `SPOOL`: emptied, or kept and
/// added to (`append`: mysql `tee`, `SPOOL … APPEND`).
pub fn start_output(path: &Path, append: bool) -> std::io::Result<()> {
    if append {
        append_text(path, "")
    } else {
        write_text(path, "")
    }
}

/// Adds `text` to the end of `path` (made when missing).
pub fn append_text(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
    f.write_all(text.as_bytes())
}

/// Adds one block's output to the output file, ending it with a newline.
pub fn append_output(path: &Path, text: &str) -> std::io::Result<()> {
    if text.ends_with('\n') { append_text(path, text) } else { append_text(path, &format!("{text}\n")) }
}

/// Paths that complete `prefix` (file path completion): entries of its
/// folder whose names start with its last part; folders end with `/`.
pub fn complete_path(prefix: &str, base: &Path) -> Vec<String> {
    let typed = Path::new(prefix);
    let (dir, stem) = if prefix.ends_with('/') {
        (typed.to_path_buf(), String::new())
    } else {
        (
            typed.parent().map(Path::to_path_buf).unwrap_or_default(),
            typed.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
        )
    };
    let folder = resolve(&dir, None, base);
    let Ok(entries) = std::fs::read_dir(&folder) else { return Vec::new() };
    // What goes before each name: the folder as typed, with one `/` (a typed
    // `sub/` or `/` already ends with it).
    let lead = match dir.to_string_lossy().into_owned() {
        d if d.is_empty() => String::new(),
        d if d.ends_with('/') => d,
        d => format!("{d}/"),
    };
    let mut out: Vec<String> = entries
        .filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') && !stem.starts_with('.') || !name.starts_with(&stem) {
                return None;
            }
            let slash = if e.file_type().ok()?.is_dir() { "/" } else { "" };
            Some(format!("{lead}{name}{slash}"))
        })
        .collect();
    out.sort();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_paths_resolve_from_the_running_file() {
        let cwd = Path::new("/work");
        assert_eq!(resolve(Path::new("a.sql"), None, cwd), PathBuf::from("/work/a.sql"));
        assert_eq!(resolve(Path::new("a.sql"), Some(Path::new("/scripts")), cwd), PathBuf::from("/scripts/a.sql"));
        assert_eq!(resolve(Path::new("/x/a.sql"), Some(Path::new("/scripts")), cwd), PathBuf::from("/x/a.sql"));
    }

    #[test]
    fn output_files_start_empty_or_append() {
        let dir = std::env::temp_dir().join(format!("jnana-term-{}", uuid::Uuid::new_v4()));
        let path = dir.join("out.txt");
        start_output(&path, false).unwrap();
        append_output(&path, "one").unwrap();
        start_output(&path, true).unwrap();
        append_output(&path, "two\n").unwrap();
        assert_eq!(read_text(&path).unwrap(), "one\ntwo\n");
        start_output(&path, false).unwrap();
        assert_eq!(read_text(&path).unwrap(), "");
        assert_eq!(complete_path("ou", &dir), vec!["out.txt".to_string()]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_part_file_replaces_the_file_only_when_kept() {
        use std::io::Write as _;
        let dir = std::env::temp_dir().join(format!("jnana-term-{}", uuid::Uuid::new_v4()));
        let path = dir.join("out.csv");
        write_text(&path, "old").unwrap();
        let part = PartFile::new(&path);
        part.open().unwrap().write_all(b"half").unwrap();
        assert_eq!(read_text(&path).unwrap(), "old");
        drop(part);
        assert_eq!(read_text(&path).unwrap(), "old");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "no part is left");
        let part = PartFile::new(&path);
        part.open().unwrap().write_all(b"new").unwrap();
        part.keep().unwrap();
        assert_eq!(read_text(&path).unwrap(), "new");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn path_completion_lists_folders_hides_dot_files_and_keeps_one_slash() {
        let dir = std::env::temp_dir().join(format!("jnana-term-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        for f in ["sub/a.sql", "sub/b.sql", ".hidden.sql", "seed.sql"] {
            write_text(&dir.join(f), "select 1;").unwrap();
        }
        // Folders end with `/`; dot files only when the typed part starts with a dot.
        assert_eq!(complete_path("s", &dir), vec!["seed.sql".to_string(), "sub/".to_string()]);
        assert_eq!(complete_path("", &dir), vec!["seed.sql".to_string(), "sub/".to_string()]);
        assert_eq!(complete_path(".h", &dir), vec![".hidden.sql".to_string()]);
        // Inside a folder, typed with or without a name after its slash: one slash.
        assert_eq!(complete_path("sub/", &dir), vec!["sub/a.sql".to_string(), "sub/b.sql".to_string()]);
        assert_eq!(complete_path("sub/a", &dir), vec!["sub/a.sql".to_string()]);
        let abs = format!("{}/", dir.join("sub").display());
        assert_eq!(complete_path(&abs, Path::new("/elsewhere")), vec![format!("{abs}a.sql"), format!("{abs}b.sql")]);
        // A folder that isn't there: nothing.
        assert!(complete_path("nope/x", &dir).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }
}
