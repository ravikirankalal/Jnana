//! No crate draws the kit's spinner: it asks for every screen frame and can
//! starve the main queue. The library's `Spinner` is capped. Not here: the
//! design system's styling rule (`no_style_overrides.rs`).

use std::path::{Path, PathBuf};

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn nothing_imports_the_kits_spinner() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().expect("crates/");
    let mut files = Vec::new();
    for entry in std::fs::read_dir(crates).expect("read crates/").flatten() {
        rust_files(&entry.path().join("src"), &mut files);
    }
    assert!(files.len() > 50, "the sources are found");
    let mut found = Vec::new();
    for file in files {
        // The library's own module re-exports ours under the same words.
        if file.ends_with("ui/src/system/marks/mod.rs") {
            continue;
        }
        let text = std::fs::read_to_string(&file).expect("read a source file");
        for (line, words) in text.lines().enumerate() {
            if words.contains("spinner::Spinner") || words.contains("component::spinner") {
                found.push(format!("{}:{}", file.display(), line + 1));
            }
        }
    }
    assert!(found.is_empty(), "use jnana_ui::system::Spinner, not the kit's:\n{}", found.join("\n"));
}
