//! Calling the user when an agent needs them and Jnana is behind other
//! windows (phase 10, board "Ask before writes", "When Jnana is behind
//! other windows"): the dock or taskbar asks for attention, and on Linux
//! the system shows a notification ("Claude Code wants to update 3 rows
//! on shop-staging"), once per pending request. macOS has the dock's
//! bounce only until Jnana posts notifications as itself (never through
//! osascript, which posts as Script Editor). Then Jnana comes to the
//! front as Preferences › Agents allows.

use gpui_kit::{AppContext as _, AsyncApp};

use super::Target;
use super::collab_tools::front;

/// The calls already made, by key (one pending request or approval):
/// each is called once, never again for the same one.
#[derive(Default)]
struct Called(std::collections::HashSet<String>);
impl gpui_kit::Global for Called {}

/// The most keys kept: past it the oldest calls are forgotten (their
/// requests ended long ago).
const CALLED_MAX: usize = 512;

/// Whether `key` is called now: false when it was already.
fn first_call(called: &mut Called, key: &str) -> bool {
    if called.0.contains(key) {
        return false;
    }
    if called.0.len() >= CALLED_MAX {
        called.0.clear();
    }
    called.0.insert(key.to_string())
}

/// Calls the user with `text` when Jnana's window isn't the active one,
/// once per `key` (a pending request), then brings it to the front as the
/// preference allows.
pub(super) fn call_user(t: &Target, key: &str, text: &str, cx: &mut AsyncApp) {
    let behind = cx.update_window(t.window, |_, window, _| !window.is_window_active()).unwrap_or(false);
    if behind && cx.update(|cx| first_call(cx.default_global::<Called>(), key)) {
        let _ = cx.update_window(t.window, |_, window, _| window.request_attention());
        notify(text);
    }
    front(t, true, cx);
}

/// The program that shows a system notification on this platform, if one
/// may: Linux's `notify-send`. Never on macOS: `osascript` would post it
/// as Script Editor (and launch it); the dock's bounce calls the user
/// there until Jnana posts notifications as itself. Windows has the
/// taskbar's flash only.
fn notifier() -> Option<&'static str> {
    cfg!(target_os = "linux").then_some("notify-send")
}

/// A system notification, best effort (see [`notifier`]).
fn notify(text: &str) {
    if let Some(program) = notifier() {
        let args = vec!["Jnana".to_string(), text.to_string()];
        // A missing program is fine; a thread reaps it so it leaves no
        // zombie.
        let spawned = std::process::Command::new(program)
            .args(args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        if let Ok(mut child) = spawned {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_osascript() {
        assert_ne!(notifier(), Some("osascript"));
        if cfg!(target_os = "macos") {
            assert_eq!(notifier(), None, "macOS: the dock's bounce only");
        }
    }

    #[test]
    fn one_call_per_request() {
        let mut called = Called::default();
        assert!(first_call(&mut called, "request:r14"));
        assert!(!first_call(&mut called, "request:r14"), "never repeated for the same request");
        assert!(first_call(&mut called, "request:r15"));
    }
}
