//! The schema tabs in the window (phase 34): one for each table and
//! connection, opened, chosen, closed, moved with a merge and drawn in the
//! bar.
//!
//! A schema tab is bound to its table for its whole life, holds nothing and
//! is never renamed, so closing one never asks.
//!
//! Not here: what a schema tab shows (`jnana_schema::SchemaTab`, its path row
//! too); the bar's widths and scrolling (tab_widths.rs, tab_chrome.rs); what
//! agents are told of one (agents/schema_tabs.rs).

use std::collections::HashMap;

use gpui_kit::component::button::Button;
use gpui_kit::component::tab::Tab;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::{
    AppContext as _, Context, Entity, EntityId, InteractiveElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, prelude::FluentBuilder as _,
};
use jnana_connections::ConnectionRegistry;
use jnana_query::TableTarget;
use jnana_schema::{SchemaTab, SchemaTabEvent};
use jnana_ui::AppIcon;
use uuid::Uuid;

use super::tab_chrome::page_tab_menu;
use super::{Workspace, tab_close};

/// A schema tab a merge moved, so that Undo moves it back.
pub(super) struct MovedSchema {
    schema: SharedString,
    name: SharedString,
    /// The kept connection had this table's schema tab already: it stays.
    kept_had: bool,
}

impl Workspace {
    /// Every schema tab, on any connection, in the order they opened.
    pub fn schema_tabs(&self) -> Vec<Entity<SchemaTab>> {
        self.schemas.iter().map(|(_, t)| t.clone()).collect()
    }

    /// The schema tabs of `connection`.
    pub(crate) fn schemas_of(&self, connection: Uuid) -> Vec<Entity<SchemaTab>> {
        self.schemas.iter().filter(|(c, _)| *c == connection).map(|(_, t)| t.clone()).collect()
    }

    /// The schema tab in front of the connection in front, if one is.
    pub fn front_schema(&self) -> Option<Entity<SchemaTab>> {
        let id = self.conns.front_other()?;
        self.schemas.iter().find(|(_, t)| t.entity_id().as_u64() == id).map(|(_, t)| t.clone())
    }

    /// The schema tab of `schema.name` on `connection`, if one is open.
    pub(super) fn find_schema_tab(&self, connection: Uuid, schema: &str, name: &str, cx: &gpui_kit::App) -> Option<Entity<SchemaTab>> {
        self.schemas_of(connection).into_iter().find(|t| {
            let t = t.read(cx);
            t.schema().as_ref() == schema && t.name().as_ref() == name
        })
    }

    /// Brings the schema tab of `schema.name` on `connection` to the front,
    /// opening it when there is none. Not counted for Frequently opened.
    pub fn open_schema_tab(&mut self, connection: Uuid, schema: SharedString, name: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        if ConnectionRegistry::global(cx).read(cx).profile(connection).is_none() {
            return;
        }
        self.leave_start_page(cx);
        self.open_conn_tab(connection, window, cx);
        ConnectionRegistry::global(cx).update(cx, |c, cx| c.set_active(connection, cx));
        match self.find_schema_tab(connection, &schema, &name, cx) {
            Some(tab) => self.select_schema(&tab, window, cx),
            None => _ = self.add_schema_tab(connection, schema, name, true, window, cx),
        }
    }

    /// "Show schema" of the table tab in front: the table on show, which a
    /// followed key may have changed.
    pub(super) fn show_schema_of_front(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((connection, target)) = self.front_query().and_then(|tab| {
            let tab = tab.read(cx);
            Some((tab.connection(cx)?, tab.table_target()?.clone()))
        }) else {
            return;
        };
        self.open_schema_tab(connection, target.schema().clone(), target.name().clone(), window, cx);
    }

    /// Puts a new schema tab last in `connection`'s bar, in front when
    /// `front`. It reads nothing until it is drawn.
    pub(super) fn add_schema_tab(
        &mut self,
        connection: Uuid,
        schema: SharedString,
        name: SharedString,
        front: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<SchemaTab> {
        let tab = self.make_schema_tab(connection, schema, name, window, cx);
        self.schemas.push((connection, tab.clone()));
        // After the bar's last tab, like any tab.
        self.place_in_bar(connection, tab.entity_id());
        self.dismiss_closed_note(cx);
        if front {
            self.leave_start_page(cx);
            self.conns.show_other(connection, tab.entity_id().as_u64());
            self.focus_front(window, cx);
        }
        self.persist_session(cx);
        cx.notify();
        tab
    }

    fn make_schema_tab(&mut self, connection: Uuid, schema: SharedString, name: SharedString, window: &mut Window, cx: &mut Context<Self>) -> Entity<SchemaTab> {
        let tab = cx.new(|cx| SchemaTab::new(connection, schema, name, window, cx));
        let subscription = cx.subscribe_in(&tab, window, |this, tab, event: &SchemaTabEvent, window, cx| {
            let (connection, schema, name) = {
                let tab = tab.read(cx);
                (tab.connection(), tab.schema().clone(), tab.name().clone())
            };
            match event {
                SchemaTabEvent::OpenSchema { schema, name } => this.open_schema_tab(connection, schema.clone(), name.clone(), window, cx),
                SchemaTabEvent::ShowRows => this.open_table(connection, schema, name, window, cx),
                SchemaTabEvent::EditSchema => this.open_edit_schema(connection, schema, name, None, window, cx),
            }
        });
        self.schema_subscriptions.insert(tab.entity_id(), subscription);
        tab
    }

    pub(super) fn select_schema(&mut self, tab: &Entity<SchemaTab>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(connection) = self.schemas.iter().find(|(_, t)| t == tab).map(|(c, _)| *c) else { return };
        let switched = self.conns.active_id() != Some(connection);
        self.leave_start_page(cx);
        self.conns.show_other(connection, tab.entity_id().as_u64());
        if switched {
            self.bring_forward(connection, cx);
        }
        self.persist_session(cx);
        self.focus_front(window, cx);
        cx.notify();
    }

    /// Brings the tab with entity id `id` forward when it is a schema tab;
    /// whether it was one.
    pub(super) fn show_schema(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(tab) = self.schemas.iter().find(|(_, t)| t.entity_id() == id).map(|(_, t)| t.clone()) else { return false };
        self.select_schema(&tab, window, cx);
        true
    }

    /// Closes schema tab `tab`: it holds nothing, so it never asks.
    pub(super) fn close_schema(&mut self, tab: &Entity<SchemaTab>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.schemas.iter().any(|(_, t)| t == tab) {
            return;
        }
        self.note_closed_schema(tab, cx);
        log::info!("tab closed: schema tab \u{201C}{}\u{201D} (close_schema)", tab.read(cx).title());
        let next = self.next_front_after_close(tab.entity_id());
        self.forget_schema(tab.entity_id());
        // Its bar neighbour comes forward, whatever its kind.
        self.bring_forward_after_close(next, window, cx);
        self.persist_session(cx);
        self.focus_front(window, cx);
        cx.notify();
    }

    /// Takes schema tab `id` out of the window.
    pub(super) fn forget_schema(&mut self, id: EntityId) {
        self.schemas.retain(|(_, t)| t.entity_id() != id);
        self.schema_subscriptions.remove(&id);
        self.forget_in_bar(id);
        self.conns.clear_other(id.as_u64());
        self.nav.remove(id);
    }

    /// Takes every schema tab of `connection`, as its tab closes.
    pub(super) fn drop_schemas(&mut self, connection: Uuid) {
        for tab in self.schemas_of(connection) {
            self.forget_schema(tab.entity_id());
        }
    }

    /// The same table's schema tab on `to` instead, where the old one stood.
    fn rehome_schema(&mut self, tab: &Entity<SchemaTab>, to: Uuid, window: &mut Window, cx: &mut Context<Self>) -> EntityId {
        let name = tab.read(cx).name().clone();
        self.retarget_schema(tab, to, name, window, cx)
    }

    /// A schema tab of `name` on `to` where `tab` stood (a schema tab is
    /// bound to its table: after a rename it is another tab).
    pub(super) fn retarget_schema(&mut self, tab: &Entity<SchemaTab>, to: Uuid, name: SharedString, window: &mut Window, cx: &mut Context<Self>) -> EntityId {
        let schema = tab.read(cx).schema().clone();
        let new = self.make_schema_tab(to, schema, name, window, cx);
        let (old, id) = (tab.entity_id(), new.entity_id());
        if let Some(entry) = self.schemas.iter_mut().find(|(_, t)| t == tab) {
            *entry = (to, new);
        }
        self.schema_subscriptions.remove(&old);
        for order in self.bar_order.values_mut() {
            for at in order.iter_mut().filter(|at| **at == old) {
                *at = id;
            }
        }
        if self.conns.get(to).is_some_and(|c| c.other_front == Some(old.as_u64())) {
            self.conns.set_other_front(to, id.as_u64());
        }
        self.conns.clear_other(old.as_u64());
        self.nav.remove(old);
        id
    }

    /// A merge (phase 15c): `from`'s schema tabs go to `to`, one for each
    /// table still. With what moved, for Undo, and each tab's new id (the
    /// kept one's where `to` had the table already).
    pub(super) fn merge_schemas(
        &mut self,
        from: Uuid,
        to: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Vec<MovedSchema>, HashMap<EntityId, EntityId>) {
        let mut moved = Vec::new();
        let mut ids = HashMap::new();
        for tab in self.schemas_of(from) {
            let (schema, name) = {
                let t = tab.read(cx);
                (t.schema().clone(), t.name().clone())
            };
            let old = tab.entity_id();
            let there = self.find_schema_tab(to, &schema, &name, cx).map(|t| t.entity_id());
            let new = match there {
                Some(there) => {
                    let front = self.conns.get(to).is_some_and(|c| c.other_front == Some(old.as_u64()));
                    self.forget_schema(old);
                    if front {
                        self.conns.set_other_front(to, there.as_u64());
                    }
                    there
                }
                None => self.rehome_schema(&tab, to, window, cx),
            };
            ids.insert(old, new);
            moved.push(MovedSchema { schema, name, kept_had: there.is_some() });
        }
        (moved, ids)
    }

    /// Undo of a merge: what [`Self::merge_schemas`] moved goes back to
    /// `dropped`. The ids of the tabs that are there now.
    pub(super) fn unmerge_schemas(
        &mut self,
        moved: &[MovedSchema],
        kept: Uuid,
        dropped: Uuid,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<EntityId> {
        let mut back = Vec::new();
        for entry in moved {
            let there = self.find_schema_tab(kept, &entry.schema, &entry.name, cx);
            match there {
                Some(tab) if !entry.kept_had => back.push(self.rehome_schema(&tab, dropped, window, cx)),
                _ if entry.kept_had => _ = self.add_schema_tab(dropped, entry.schema.clone(), entry.name.clone(), false, window, cx),
                // Closed since the merge: it stays closed.
                _ => {}
            }
        }
        back
    }

    /// Whether a schema or Edit schema tab of `target` is open on
    /// `connection`: its table tab is then named "…, rows", to tell them
    /// apart.
    pub(super) fn has_schema_tab(&self, connection: Uuid, target: &TableTarget, cx: &gpui_kit::App) -> bool {
        self.find_schema_tab(connection, target.schema(), target.name(), cx).is_some()
            || self.find_edit_tab(connection, target.schema(), target.name(), cx).is_some()
    }

    /// The schema tabs of `connection` for its strip: the layers mark, the
    /// table's name and the close button. `line` and `labels` as for the
    /// terminal tabs.
    pub(super) fn render_schema_tabs(
        &self,
        connection: Uuid,
        line: gpui_kit::Hsla,
        labels: &HashMap<EntityId, SharedString>,
        cx: &mut Context<Self>,
    ) -> Vec<Tab> {
        // Behind the first page no tab is lit.
        let front = self.conns.front_other().filter(|_| !self.start_page_open());
        let cover = cx.theme().title_bar;
        self.schemas_of(connection)
            .into_iter()
            .map(|tab| {
                let (title, full, schema) = {
                    let t = tab.read(cx);
                    (t.title(), t.full_title(), t.schema().clone())
                };
                let label = labels.get(&tab.entity_id()).cloned().unwrap_or_else(|| title.clone());
                let tip: SharedString = format!("{title}\n{schema} · schema tab").into();
                let group: SharedString = format!("schema-tab-{}", tab.entity_id()).into();
                let is_front = front == Some(tab.entity_id().as_u64());
                let close = tab.clone();
                let (id, workspace) = (tab.entity_id(), cx.entity().downgrade());
                Tab::new()
                    .group(group.clone())
                    .child(jnana_ui::tab_label(label))
                    .child(jnana_ui::tab_title_mark(None))
                    .aria_label(full)
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    .prefix(jnana_ui::tab_prefix(jnana_ui::tab_kind_icon(AppIcon::SchemaMap, jnana_ui::TabKind::Schema, is_front, cx)))
                    .suffix(jnana_ui::tab_suffix(
                        h_flex().items_center().when(is_front, |row| row.child(page_tab_menu(id, workspace))).child(tab_close(
                            group,
                            is_front,
                            false,
                            cover,
                            Button::new(("close-schema", tab.entity_id().as_u64()))
                                .accessibility_label("Close tab")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    // Not a click on the tab itself (see the query tab's).
                                    cx.stop_propagation();
                                    log::info!("tab close asked: the schema tab's \u{00D7} button");
                                    this.close_schema(&close, window, cx)
                                })),
                        )),
                        is_front.then_some(line),
                    ))
            })
            .collect()
    }
}
