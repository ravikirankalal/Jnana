//! Query names on a terminal's blocks (phase 12d, board TerminalRules):
//! naming an input before it runs, and Rename on a block.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{AppContext as _, Context, Window};
use jnana_db::console::Step;

use super::TerminalTab;
use crate::block::{BlockName, NameBy, RunBy};
use crate::names::{self, Plan, Who, api};
use crate::tab::sql_key;

/// Whether a run takes `kept`, a name History keeps for its SQL: one the
/// user gave, always; an agent's, only for an agent's run (QA Run 11b:
/// the user's typed `lksdf;` was named "R11b e1", the agent's name for it).
pub(super) fn keeps_name(kept: &BlockName, by_agent: bool) -> bool {
    match kept.by {
        NameBy::User => true,
        NameBy::Agent(_) => by_agent,
        NameBy::Jnana => false,
    }
}

impl TerminalTab {
    /// Names the statements of `input` (parsed into `steps`) for whoever
    /// runs it next, and whether it splits into one block per statement.
    pub(super) fn plan_names(&mut self, input: &str, steps: &[Step], from_settings: bool, cx: &mut Context<Self>) -> Plan {
        // The settings sheet's commands are never named.
        if from_settings {
            return Plan { names: vec![None; steps.len()], pieces: None };
        }
        let sql: Vec<Option<&str>> = steps.iter().map(|s| if let Step::Sql { text, .. } = s { Some(text.as_str()) } else { None }).collect();
        let next = self.collab.next.as_mut();
        let agent_name = self.agent.as_ref().map(|a| a.name.to_string()).or_else(|| next.as_ref().and_then(|n| n.guest.clone())).unwrap_or_else(|| "Agent".into());
        let by_agent = next.as_ref().is_some_and(|n| n.by == RunBy::Agent);
        let (sent, added, dry_run, ask_name) = match next {
            Some(n) => (std::mem::take(&mut n.names), n.added.clone(), n.dry_run, n.ask_name.take()),
            None => Default::default(),
        };
        let who = Who {
            names_on: api::names_in_terminal(cx),
            agent: by_agent.then_some((agent_name.as_str(), sent.as_slice())),
            ask: ask_name.as_deref().map(|n| (n, agent_name.as_str())),
            added: &added,
            // A dry run names itself; the real run after it takes its name.
            dry_named: (!dry_run).then_some(&self.collab.dry_named),
        };
        let mut plan = names::plan(input, &sql, self.engine, &who, !dry_run);
        // A name someone gave this query elsewhere (a rename in History)
        // stays: Jnana's own name never replaces it. QA Run 11b: an
        // agent's name stays the agent's; a statement the user types never
        // takes it.
        for (name, sql) in plan.names.iter_mut().zip(&sql) {
            if let (Some(n), Some(sql)) = (name.as_mut(), sql)
                && n.by == NameBy::Jnana
                && let Some(kept) = api::kept_name(self.connection, self.engine, sql, cx).filter(|k| keeps_name(k, by_agent))
            {
                *n = kept;
            }
        }
        // A dry run's name serves the one real run after it: any agent run
        // uses up the names kept so far (taken, or abandoned when its real
        // run never came), and a dry run keeps its own for the next.
        if by_agent {
            self.collab.dry_named.clear();
        }
        if dry_run {
            for (name, sql) in plan.names.iter().zip(&sql) {
                if let (Some(n), Some(sql)) = (name, sql) {
                    self.collab.dry_named.insert(sql_key(sql), n.clone());
                }
            }
        }
        plan
    }

    /// The block being renamed in place, if any.
    pub fn renaming(&self) -> Option<u64> {
        self.renaming.as_ref().map(|(id, ..)| *id)
    }

    /// Rename on a block (its name line's Rename, its ⋯ menu): an editable
    /// field in place of the name. ↵ keeps it, Esc leaves it.
    pub fn start_rename(&mut self, block: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(current) = self.block_by_id(block).filter(|b| b.statements.iter().any(|s| !names::is_command(s))).map(|b| b.name().unwrap_or_default().to_string()) else {
            return;
        };
        let field = cx.new(|cx| InputState::new(window, cx).placeholder("Name this query").default_value(current));
        let sub = cx.subscribe_in(&field, window, move |this, field, e: &InputEvent, window, cx| match e {
            InputEvent::PressEnter { .. } => {
                let text = field.read(cx).value().to_string();
                this.renaming = None;
                this.rename_block(block, Some(&text), cx);
                this.focus_prompt(window, cx);
            }
            InputEvent::Blur => {
                if this.renaming.as_ref().is_some_and(|(id, ..)| *id == block) {
                    this.renaming = None;
                    cx.notify();
                }
            }
            _ => {}
        });
        field.update(cx, |f, cx| f.focus(window, cx));
        self.renaming = Some((block, field, sub));
        cx.notify();
    }

    /// ⌘K › Rename query… with a block selected (else the last named
    /// block): the same in-place rename. False when there is none.
    pub fn rename_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let target = self
            .selected
            .and_then(|ix| self.blocks.get(ix))
            .or_else(|| self.blocks.iter().rev().find(|b| b.name.is_some()))
            .map(|b| b.id);
        match target {
            Some(id) => {
                self.start_rename(id, window, cx);
                self.renaming.is_some()
            }
            None => false,
        }
    }

    /// Leaves a rename (Esc); whether one was open.
    pub(super) fn cancel_rename(&mut self, cx: &mut Context<Self>) -> bool {
        let open = self.renaming.take().is_some();
        if open {
            cx.notify();
        }
        open
    }

    /// Renames block `block`'s query: `Some(name)` is the user's from now
    /// on; `None` (Let Jnana name it) hands it back to Jnana's name from
    /// the SQL. The block updates in place, History keeps the new name
    /// (and so every list), and a dry run's real run takes it.
    pub fn rename_block(&mut self, block: u64, name: Option<&str>, cx: &mut Context<Self>) -> Option<BlockName> {
        let engine = self.engine;
        let b = self.block_by_id_mut(block)?;
        let sql = b.statements.iter().rev().find(|s| !names::is_command(s)).cloned()?;
        let old = b.name.clone();
        let new = match name.map(names::clean) {
            Some(text) if text.is_empty() => return None,
            Some(text) if old.as_ref().is_some_and(|o| o.text == text) => return old,
            Some(text) => BlockName { was: old.as_ref().map(|o| o.text.clone()), ..BlockName::new(text, NameBy::User) },
            None => BlockName { was: old.as_ref().map(|o| o.text.clone()), ..BlockName::new(api::generate(&sql, engine)?, NameBy::Jnana) },
        };
        b.name = Some(new.clone());
        let dry_run = b.agent.as_ref().is_some_and(|a| a.dry_run);
        if dry_run {
            self.collab.dry_named.insert(sql_key(&sql), new.clone());
        }
        api::record_rename(self.connection, engine, &sql, &new, cx);
        self.save(cx);
        cx.notify();
        Some(new)
    }

    /// A query renamed elsewhere (⌘K, Rename query… in History): this
    /// terminal's blocks of the same statement update in place.
    pub fn apply_rename(&mut self, sql: &str, name: &str, by: NameBy, cx: &mut Context<Self>) {
        let key = sql_key(sql);
        let mut changed = false;
        for b in &mut self.blocks {
            // QA Run 11b: an agent's name goes only on blocks an agent ran,
            // never on one the user typed.
            if matches!(by, NameBy::Agent(_)) && b.by() != RunBy::Agent {
                continue;
            }
            if b.statements.iter().any(|s| sql_key(s) == key) && b.name.as_ref().is_none_or(|n| n.text != name) {
                b.name = Some(BlockName { was: b.name.as_ref().map(|n| n.text.clone()), ..BlockName::new(names::clean(name), by.clone()) });
                changed = true;
            }
        }
        if changed {
            self.save(cx);
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::keeps_name;
    use crate::block::{BlockName, NameBy};

    /// QA Run 11b: History's name for a statement goes on a block the
    /// user types only when the user gave it; an agent's stays the agent's.
    #[test]
    fn a_typed_statement_never_takes_an_agent_s_name() {
        let agent = BlockName::new("R11b e1", NameBy::Agent("Qa31Bot".into()));
        let user = BlockName::new("My check", NameBy::User);
        assert!(!keeps_name(&agent, false), "typed: not the agent's name");
        assert!(keeps_name(&agent, true), "the agent's run keeps it");
        assert!(keeps_name(&user, false) && keeps_name(&user, true), "the user's name, always");
    }
}
