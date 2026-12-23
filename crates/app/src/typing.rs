//! Whether the user is typing in a text field of Jnana now (an editor, a
//! cell, a prompt, any input), so that nothing an agent does takes the
//! keyboard from them.
//!
//! Not here: what waits or stays put because of it (`workspace::agent_ui`
//! for tabs, `agents::hold` for Review, `agents::hello` for the first
//! connect).

use std::time::{Duration, Instant};

use gpui_kit::component::WindowExt as _;
use gpui_kit::{App, Global, Window};

/// How long after their last key the user still counts as typing.
pub const PAUSE: Duration = Duration::from_secs(5);

#[derive(Default)]
struct LastKey(Option<Instant>);

impl Global for LastKey {}

/// Notes every key pressed, from now on.
pub(crate) fn watch(cx: &mut App) {
    cx.observe_keystrokes(|_, _, cx| {
        // The executor's clock (a test's advances with it).
        let now = cx.background_executor().now();
        cx.default_global::<LastKey>().0 = Some(now);
    })
    .detach();
}

/// The keyboard is in a text field and a key was pressed in the last
/// [`PAUSE`].
pub(crate) fn user_typing(window: &mut Window, cx: &mut App) -> bool {
    let Some(last) = cx.try_global::<LastKey>().and_then(|l| l.0) else { return false };
    // No kit root yet (the window is still being built): no field either.
    cx.background_executor().now().saturating_duration_since(last) < PAUSE
        && window.root::<gpui_kit::base::Root>().flatten().is_some()
        && window.focused_input(cx).is_some()
}
