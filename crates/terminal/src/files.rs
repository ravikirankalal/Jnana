//! The file side of the clients' file commands (decisions 10 and 11): the
//! console parses them, the terminal reads and writes the files here. Only
//! files: nothing here starts a program.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use crate::block::Table;
use crate::console::DataFormat;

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
    std::fs::read_to_string(path)
}

/// Writes `text` to `path`, replacing it (`\w`, `SAVE`).
pub fn write_text(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, text)
}

/// Starts (truncates) an output file for `\o`, `tee`, `SPOOL`.
pub fn start_output(path: &Path) -> std::io::Result<()> {
    write_text(path, "")
}

/// Adds one block's output to the output file.
pub fn append_output(path: &Path, text: &str) -> std::io::Result<()> {
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
    f.write_all(text.as_bytes())?;
    if !text.ends_with('\n') {
        f.write_all(b"\n")?;
    }
    Ok(())
}

/// Writes a result as data (`\copy (query) TO 'file' CSV`); the row count.
pub fn write_data(path: &Path, table: &Table, format: DataFormat) -> std::io::Result<usize> {
    let text = match format {
        DataFormat::Csv => table.to_csv(),
        DataFormat::Tsv => table.to_tsv(),
    };
    write_text(path, &format!("{text}\n"))?;
    Ok(table.rows.len())
}

/// Reads a data file into rows (`\copy t FROM 'file'`), the header line
/// first when it names the columns.
pub fn read_data(path: &Path, format: DataFormat) -> std::io::Result<Vec<Vec<String>>> {
    let text = std::fs::read_to_string(path)?;
    Ok(match format {
        DataFormat::Tsv => text.lines().filter(|l| !l.is_empty()).map(|l| l.split('\t').map(str::to_string).collect()).collect(),
        DataFormat::Csv => parse_csv(&text),
    })
}

fn parse_csv(text: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match (c, quoted) {
            ('"', true) if chars.peek() == Some(&'"') => {
                field.push('"');
                chars.next();
            }
            ('"', true) => quoted = false,
            ('"', false) if field.is_empty() => quoted = true,
            (',', false) => row.push(std::mem::take(&mut field)),
            ('\r', false) => {}
            ('\n', false) => {
                row.push(std::mem::take(&mut field));
                rows.push(std::mem::take(&mut row));
            }
            (c, _) => field.push(c),
        }
    }
    if !field.is_empty() || !row.is_empty() {
        row.push(field);
        rows.push(row);
    }
    rows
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
    let mut out: Vec<String> = entries
        .filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') && !stem.starts_with('.') || !name.starts_with(&stem) {
                return None;
            }
            let slash = if e.file_type().ok()?.is_dir() { "/" } else { "" };
            Some(format!("{}{name}{slash}", if dir.as_os_str().is_empty() { String::new() } else { format!("{}/", dir.display()) }))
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
    fn data_round_trip() {
        let dir = std::env::temp_dir().join(format!("jnana-term-{}", uuid::Uuid::new_v4()));
        let path = dir.join("out.csv");
        let t = Table { columns: vec!["a".into(), "b".into()], rows: vec![vec![Some("1".into()), Some("x,\"y\"".into())]] };
        assert_eq!(write_data(&path, &t, DataFormat::Csv).unwrap(), 1);
        let rows = read_data(&path, DataFormat::Csv).unwrap();
        assert_eq!(rows, vec![vec!["a".to_string(), "b".into()], vec!["1".into(), "x,\"y\"".into()]]);
        assert_eq!(complete_path("ou", &dir), vec!["out.csv".to_string()]);
        let _ = std::fs::remove_dir_all(dir);
    }
}
