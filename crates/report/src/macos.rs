//! macOS's own crash report (`Jnana-*.ips`), read for one thing: the
//! function names on the thread that crashed. Nothing else in the file (its
//! paths, the machine's name, the images) is taken.
//!
//! Not here: deciding whether a run crashed (`reporter.rs`).

use std::path::Path;

use chrono::{DateTime, Utc};
use serde_json::Value;

const MAX_FRAMES: usize = 60;

/// The faulting thread's function names, innermost first, from the report of
/// process `pid` written since `since`.
pub(crate) fn functions(folder: &Path, pid: u32, since: DateTime<Utc>) -> Option<Vec<String>> {
    let since = std::time::SystemTime::from(since);
    std::fs::read_dir(folder).ok()?.flatten().find_map(|entry| {
        let name = entry.file_name();
        let name = name.to_str()?.to_ascii_lowercase();
        if !(name.starts_with("jnana") && name.ends_with(".ips")) || entry.metadata().ok()?.modified().ok()? < since {
            return None;
        }
        // A one-line header, then the report as one JSON value.
        let text = std::fs::read_to_string(entry.path()).ok()?;
        let body: Value = serde_json::from_str(text.split_once('\n')?.1).ok()?;
        if body["pid"].as_u64() != Some(u64::from(pid)) {
            return None;
        }
        let thread = usize::try_from(body["faultingThread"].as_u64()?).ok()?;
        let names: Vec<String> = body["threads"][thread]["frames"]
            .as_array()?
            .iter()
            .filter_map(|f| f["symbol"].as_str())
            .filter(|s| !s.contains('/'))
            .take(MAX_FRAMES)
            .map(str::to_string)
            .collect();
        (!names.is_empty()).then_some(names)
    })
}
