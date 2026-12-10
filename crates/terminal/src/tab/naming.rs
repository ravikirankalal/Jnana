//! Query names on a terminal's blocks (phase 12d, board TerminalRules):
//! naming an input before it runs, and Rename on a block.

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{AppContext as _, Context, Window};
use jnana_db::console::Step;

use super::TerminalTab;
use crate::block::{BlockName, NameBy, RunBy};
use crate::names::{self, Plan, Who, api};
use crate::tab::sql_key;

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
        // stays: Jnana's own name never replaces it.
        for (name, sql) in plan.names.iter_mut().zip(&sql) {
            if let (Some(n), Some(sql)) = (name.as_mut(), sql)
                && n.by == NameBy::Jnana
                && let Some(kept) = api::kept_name(self.connection, self.engine, sql, cx)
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
        let Some(current) = self.blocks.iter().find(|b| b.id == block).filter(|b| b.statements.iter().any(|s| !names::is_command(s))).map(|b| b.name().unwrap_or_default().to_string()) else {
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
        let b = self.blocks.iter_mut().find(|b| b.id == block)?;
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
