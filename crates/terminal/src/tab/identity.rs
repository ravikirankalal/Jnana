//! Agent names in the terminal (phase 17, part 17i). The agent's session
//! (`AgentSession.name`) keeps the program's name: it is the key for Always
//! allow, allowed clients and agent mode. The registered name ("RaviBot")
//! is for showing only: the block heads, the strip and the cards draw it,
//! and its AgentMark (or name) opens AgentDetails, filled from what the app
//! pushes here. Rename… is the app's: the terminal emits
//! [`TerminalEvent::RenameAgent`] and shows the answer.

use gpui_kit::{AnyElement, Context, IntoElement as _, SharedString};
use jnana_ui::{AgentDetails, AgentTrigger};

use super::{TerminalEvent, TerminalTab};

/// Who the agent working here is, as the user sees it (decisions 31 to 38).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentIdentity {
    /// The registered name ("RaviBot").
    pub name: SharedString,
    /// The program and its path, as Jnana checked them.
    pub program: String,
    pub path: String,
    /// The agent's working folder as Jnana read it (`None`: not known).
    pub folder: Option<String>,
    pub purpose: Option<String>,
    pub started: Option<chrono::DateTime<chrono::Local>>,
    /// The session id ("as_7f3a91c2"): Rename… needs it.
    pub session: Option<String>,
    /// What it holds ("shop-dev, Terminal 1").
    pub holds: Option<String>,
}

/// AgentDetails' state here: what the app pushed, and the rename field.
#[derive(Default)]
pub(crate) struct Identity {
    pub agent: Option<AgentIdentity>,
    pub renaming: bool,
    pub rename_error: Option<String>,
}

/// Relabels the blocks (and notes) shown under `old` to `new`; whether any
/// changed.
pub(crate) fn relabel(blocks: &mut [crate::Block], old: &str, new: &str) -> bool {
    let mut changed = false;
    for b in blocks.iter_mut() {
        if let Some(a) = b.agent.as_mut()
            && a.display.as_deref() == Some(old)
        {
            a.display = Some(new.to_string());
            changed = true;
        }
        if b.note_by.as_deref() == Some(old) {
            b.note_by = Some(new.to_string());
            changed = true;
        }
    }
    changed
}

impl TerminalTab {
    /// The agent's registered name and details (17i), pushed by the app
    /// after `set_agent` and again on register, rename and hold changes.
    /// `None` (before it registers): the program's name shows, as before.
    pub fn set_agent_identity(&mut self, identity: Option<AgentIdentity>, cx: &mut Context<Self>) {
        if self.identity.agent != identity {
            // A new name closes the rename field.
            if self.identity.agent.as_ref().map(|i| &i.name) != identity.as_ref().map(|i| &i.name) {
                self.identity.renaming = false;
                self.identity.rename_error = None;
                // One session, one name everywhere: a rename relabels this
                // session's blocks (names are unique among live sessions,
                // so the old name here is this session's).
                if let (Some(old), Some(new)) = (self.identity.agent.as_ref().map(|i| i.name.to_string()), identity.as_ref().map(|i| i.name.to_string()))
                    && relabel(&mut self.blocks, &old, &new)
                {
                    self.save(cx);
                }
            }
            // 17h: the agent's rows from now on carry its name.
            if let Some(session) = self.session() {
                session.set_agent_name(identity.as_ref().map(|i| i.name.as_ref()));
            }
            // Run 6: remembered with the tab, so a restored or resumed
            // terminal says the registered name, not the program's.
            if let Some(program) = self.agent.as_ref().map(|a| a.name.to_string()) {
                self.memory.named(&program, identity.as_ref().map(|i| i.name.as_ref()));
            }
            self.identity.agent = identity;
            cx.notify();
        }
    }

    pub fn agent_identity(&self) -> Option<&AgentIdentity> {
        self.identity.agent.as_ref()
    }

    /// The name the agent shows under here: its registered name, else its
    /// program's (`None`: not an agent's terminal).
    pub fn agent_display_name(&self) -> Option<String> {
        let client = self.agent.as_ref().map(|a| a.name.to_string())?;
        Some(self.identity.agent.as_ref().map(|i| i.name.to_string()).filter(|n| !n.is_empty()).unwrap_or(client))
    }

    /// The name to show for the agent whose program is `program` (a key,
    /// e.g. a transaction's writer): this terminal's agent by its
    /// registered name, else the latest block of that program's own shown
    /// name, else the program (Run 6: never the program while a name is
    /// known).
    pub(crate) fn shown_agent_name(&self, program: &str) -> String {
        if self.agent.as_ref().is_some_and(|a| a.name.as_ref() == program) {
            return self.agent_display_name().unwrap_or_else(|| program.to_string());
        }
        self.blocks
            .iter()
            .rev()
            .filter_map(|b| b.agent.as_ref())
            .find(|a| a.name == program)
            .map(|a| a.shown_name().to_string())
            .unwrap_or_else(|| program.to_string())
    }

    /// The app's answer to [`TerminalEvent::RenameAgent`]: done (the field
    /// closes; the new name comes with `set_agent_identity`), or why not
    /// (under the field, in Danger).
    pub fn set_agent_rename_result(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
        match result {
            Ok(()) => {
                self.identity.renaming = false;
                self.identity.rename_error = None;
            }
            Err(why) => {
                self.identity.renaming = true;
                self.identity.rename_error = Some(why);
            }
        }
        cx.notify();
    }

    /// Whether the rename field is open, and why the last name wasn't taken.
    pub fn agent_rename_state(&self) -> (bool, Option<&str>) {
        (self.identity.renaming, self.identity.rename_error.as_deref())
    }

    /// AgentDetails for `name` (17i), opened by `trigger`. The live
    /// session's name gets its facts and Rename…; a name from an earlier
    /// session (an old block) gets the name alone.
    pub(super) fn agent_details(&self, id: impl Into<SharedString>, name: &str, trigger: AgentTrigger, cx: &Context<Self>) -> AnyElement {
        let details = AgentDetails::new(id, name.to_string()).trigger(trigger);
        let Some(who) = self.identity.agent.as_ref().filter(|i| i.name.as_ref() == name) else {
            return details.into_any_element();
        };
        let this = cx.entity().downgrade();
        let rename_to = this.clone();
        let session = who.session.clone();
        let mut details = details
            .folder(who.folder.clone())
            .purpose(who.purpose.clone())
            .renaming(self.identity.renaming)
            .rename_error(self.identity.rename_error.clone())
            .on_renaming(move |open, _, cx| {
                let _ = this.update(cx, |t, cx| {
                    t.identity.renaming = open;
                    t.identity.rename_error = None;
                    cx.notify();
                });
            })
            .on_rename(move |typed, _, cx| {
                let _ = rename_to.update(cx, |t, cx| match session.clone() {
                    Some(session) => cx.emit(TerminalEvent::RenameAgent { session, name: typed.trim().to_string() }),
                    None => {
                        t.identity.rename_error = Some("This agent's session isn't known, so it can't be renamed here".into());
                        cx.notify();
                    }
                });
            });
        if !who.program.is_empty() {
            details = details.program(who.program.clone(), who.path.clone());
        }
        if let Some(started) = who.started {
            details = details.started(started);
        }
        if let Some(session) = &who.session {
            details = details.session(session.clone());
        }
        if let Some(holds) = &who.holds {
            details = details.holds(holds.clone());
        }
        details.into_any_element()
    }
}
