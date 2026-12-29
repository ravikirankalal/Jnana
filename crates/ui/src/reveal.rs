//! What the command that shows a file in the system's file manager is called
//! on each system.
//!
//! Not here: showing it (`App::reveal_path`), and the menus and notes that
//! offer the command (their owners).

/// "Reveal in Finder", "Show in Explorer" or "Open containing folder".
pub fn reveal_label() -> &'static str {
    if cfg!(target_os = "macos") {
        "Reveal in Finder"
    } else if cfg!(target_os = "windows") {
        "Show in Explorer"
    } else {
        "Open containing folder"
    }
}
