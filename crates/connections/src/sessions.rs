//! How a query connection is named to the user (phase 5a: Jnana assigns
//! connections itself, see `jnana_db::pool`; the phase 4 attach planner,
//! groups and pickers are gone).

/// A session's server id as the status bar, the Connections popover and
/// Activity show it: "pid 48213", "thread 12", "SID 123,45" (the engine's
/// noun, from its capabilities).
pub fn session_id_label(engine: jnana_db::Engine, session_id: &str) -> gpui_kit::SharedString {
    format!("{} {session_id}", engine.capabilities().session_noun).into()
}
