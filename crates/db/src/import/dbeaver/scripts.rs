//! A DBeaver project's SQL scripts (its `Scripts` folder) and the connection
//! each belongs to. DBeaver records that in `.dbeaver/project-metadata.json`
//! (`resources` → path → `default-datasource`); a script it has no record
//! for comes through without a connection, and the app places it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde_json::Value;

/// Bounds, so a huge linked folder can't stall the import.
const MAX_SCRIPTS: usize = 5_000;
const MAX_DEPTH: usize = 8;
const MAX_BYTES: u64 = 2 * 1024 * 1024;

/// One `.sql` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Script {
    pub path: PathBuf,
    /// The path under `Scripts/` ("reports/monthly_close.sql"), kept when copied.
    pub relative: PathBuf,
    /// DBeaver's id of the connection it belongs to, when DBeaver recorded one.
    pub connection: Option<String>,
    pub modified: Option<SystemTime>,
    pub bytes: u64,
}

/// The scripts of the project in `dir`, and whether a folder of them
/// couldn't be read.
pub fn read_project(dir: &Path) -> (Vec<Script>, bool) {
    let scripts_dir = dir.join("Scripts");
    let links = links(&dir.join(".dbeaver/project-metadata.json"));
    let mut out = Vec::new();
    let mut unread = false;
    walk(&scripts_dir, &scripts_dir, 0, &mut out, &mut unread);
    for s in &mut out {
        let key = Path::new("Scripts").join(&s.relative);
        let key = key.to_string_lossy().replace('\\', "/");
        s.connection = links.get(&key).cloned();
    }
    out.sort_by(|a, b| a.relative.cmp(&b.relative));
    (out, unread)
}

fn walk(root: &Path, dir: &Path, depth: usize, out: &mut Vec<Script>, unread: &mut bool) {
    if depth > MAX_DEPTH || out.len() >= MAX_SCRIPTS {
        return;
    }
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            *unread |= e.kind() != std::io::ErrorKind::NotFound;
            return;
        }
    };
    for e in entries.flatten() {
        let path = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let Ok(meta) = e.metadata() else { continue };
        if meta.is_dir() {
            walk(root, &path, depth + 1, out, unread);
        } else if name.to_lowercase().ends_with(".sql") && meta.len() <= MAX_BYTES && out.len() < MAX_SCRIPTS {
            let relative = path.strip_prefix(root).map(Path::to_path_buf).unwrap_or_else(|_| PathBuf::from(&name));
            out.push(Script { path, relative, connection: None, modified: meta.modified().ok(), bytes: meta.len() });
        }
    }
}

/// `Scripts/…` path → DBeaver connection id.
fn links(path: &Path) -> HashMap<String, String> {
    let Ok(text) = std::fs::read_to_string(path) else { return HashMap::new() };
    let Ok(root) = serde_json::from_str::<Value>(&text) else { return HashMap::new() };
    let Some(resources) = root.get("resources").and_then(Value::as_object) else { return HashMap::new() };
    resources
        .iter()
        .filter_map(|(k, v)| {
            let id = v.get("default-datasource").or_else(|| v.get("sql-editor-datasource")).and_then(Value::as_str)?;
            Some((k.replace('\\', "/"), id.to_string()))
        })
        .collect()
}
