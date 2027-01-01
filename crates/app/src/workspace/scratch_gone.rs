//! Telling the person, once, where what they had in a scratch tab is now: the
//! scratch files are moved into scripts as the window opens, and what moved,
//! or couldn't, is said in a toast that stays until closed.
//!
//! Not here: the move itself (`scratch_move.rs`).

use std::path::{Path, PathBuf};

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::notification::{Notification, NotificationType};
use gpui_kit::{Context, SharedString, Window};

use super::Workspace;
use crate::scratch_move::{self, Outcome};
use crate::scripts;

struct MovedToast;
struct NotMovedToast;

impl Workspace {
    /// Moves the scratch files in `dir` into scripts and says what became of
    /// them; the words said are returned (none: there was nothing to say).
    /// Before a session is restored, which may name one.
    pub fn move_scratch_files(&mut self, dir: &Path, window: &mut Window, cx: &mut Context<Self>) -> Vec<String> {
        let outcome = scratch_move::run(dir, cx);
        let moved = moved_words(&outcome);
        let failed = failed_words(&outcome);
        let said: Vec<String> = moved.iter().chain(failed.iter()).cloned().collect();
        if said.is_empty() {
            return said;
        }
        window.defer(cx, move |window, cx| {
            if let Some(words) = moved {
                window.push_notification(toast::<MovedToast>("The scratch tab is gone", words, NotificationType::Info), cx);
            }
            if let Some(words) = failed {
                window.push_notification(toast::<NotMovedToast>("A scratch file couldn’t be moved", words, NotificationType::Warning), cx);
            }
        });
        said
    }
}

fn toast<T: 'static>(title: &'static str, message: String, kind: NotificationType) -> Notification {
    Notification::new().id::<T>().title(title).message(SharedString::from(message)).with_type(kind).autohide(false).placement(gpui_kit::Anchor::BottomRight)
}

fn listed(paths: &[PathBuf]) -> String {
    paths.iter().map(|p| scripts::display_path(p)).collect::<Vec<_>>().join(", ")
}

fn moved_words(outcome: &Outcome) -> Option<String> {
    let mut said = Vec::new();
    if !outcome.moved.is_empty() {
        said.push(format!("Its text is now an ordinary script in the connection’s scripts: {}.", listed(&outcome.moved)));
    }
    if !outcome.unowned.is_empty() {
        said.push(format!("Of connections no longer here: {} (File › Open opens it).", listed(&outcome.unowned)));
    }
    (!said.is_empty()).then(|| said.join(" "))
}

fn failed_words(outcome: &Outcome) -> Option<String> {
    let said: Vec<String> = outcome.failed.iter().map(|(path, why)| format!("{} is kept as it was: {why}.", scripts::display_path(path))).collect();
    (!said.is_empty()).then(|| format!("{} Jnana tries again at the next start.", said.join(" ")))
}
