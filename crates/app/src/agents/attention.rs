//! Calling the user when an agent needs them and Jnana is behind other
//! windows (phase 10, board "Ask before writes", "When Jnana is behind
//! other windows"): the dock or taskbar asks for attention and the system
//! shows a notification ("Claude Code wants to update 3 rows on
//! shop-staging"). Then Jnana comes to the front as Preferences › Agents
//! allows.

use gpui_kit::{AppContext as _, AsyncApp};

use super::Target;
use super::collab_tools::front;

/// Calls the user with `text` when Jnana's window isn't the active one,
/// then brings it to the front as the preference allows.
pub(super) fn call_user(t: &Target, text: &str, cx: &mut AsyncApp) {
    let behind = cx
        .update_window(t.window, |_, window, _| {
            let behind = !window.is_window_active();
            if behind {
                window.request_attention();
            }
            behind
        })
        .unwrap_or(false);
    if behind {
        notify(text);
    }
    front(t, true, cx);
}

/// A system notification, best effort: macOS's `osascript`, Linux's
/// `notify-send` when installed. Windows has the taskbar's flash only.
fn notify(text: &str) {
    let text = text.replace(['"', '\\'], "");
    let cmd = if cfg!(target_os = "macos") {
        Some(("osascript", vec!["-e".to_string(), format!("display notification \"{text}\" with title \"Jnana\"")]))
    } else if cfg!(target_os = "linux") {
        Some(("notify-send", vec!["Jnana".to_string(), text]))
    } else {
        None
    };
    if let Some((program, args)) = cmd {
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
