//! Where an agent's details come from (phase 17g, decision 34). The app
//! knows the live agent sessions (program, folder, purpose, holds) and
//! owns Rename…; crates that only draw a name (the results' Activity, say)
//! ask here for a filled [`AgentDetails`] without depending on the app.

use std::rc::Rc;

use gpui_kit::{App, Global, SharedString};

use crate::system::AgentDetails;

type Fill = Rc<dyn Fn(SharedString, &str, &App) -> AgentDetails>;

/// The app's filler, set once at startup.
struct AgentDetailsSource(Fill);

impl Global for AgentDetailsSource {}

/// Registers how details are filled: `fill(id, name, cx)` returns the
/// details of the agent called `name` (its facts while its session is
/// known, the name alone otherwise), with Rename… wired.
pub fn set_agent_details_source(cx: &mut App, fill: impl Fn(SharedString, &str, &App) -> AgentDetails + 'static) {
    cx.set_global(AgentDetailsSource(Rc::new(fill)));
}

/// The details of the agent called `name`, as element `id`: filled by the
/// app when it registered a source, else the name alone.
pub fn agent_details(id: impl Into<SharedString>, name: &str, cx: &App) -> AgentDetails {
    let id = id.into();
    match cx.try_global::<AgentDetailsSource>() {
        Some(source) => (source.0.clone())(id, name, cx),
        None => AgentDetails::new(id, SharedString::from(name.to_string())),
    }
}
