//! The Edit schema tabs in the window (phase 35): one for each table and
//! connection, and as many "New table" tabs as wanted until each gets its
//! name; opened, chosen, closed with their question, moved with a merge,
//! drawn in the bar, and followed when a table is changed.
//!
//! A tab holds a draft. It is never renamed by the user, closing it asks when
//! there is something to discard, and nothing closes it while its statements
//! run.
//!
//! Not here: the page and its draft (`jnana_schema::EditSchemaTab`); the
//! schema tabs (schema_ui.rs); what agents are told of one
//! (agents/schema_tabs.rs); the quit, restart and Close connection cards
//! (leaving.rs, update_ui.rs, disconnect_ui.rs).

use std::collections::HashMap;
use std::time::Duration;

use gpui_kit::component::button::Button;
use gpui_kit::component::tab::Tab;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, h_flex};
use gpui_kit::{
    AppContext as _, Context, Entity, EntityId, InteractiveElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, prelude::FluentBuilder as _, rems, transparent_black,
};
use jnana_connections::{ConnectionRegistry, ForeignKeys, SchemaCatalog};
use jnana_query::{QueryTab, TableTarget};
use jnana_schema::{EditSchemaEvent, EditSchemaTab};
use jnana_ui::AppIcon;
use jnana_ui::system::ActionCard;
use uuid::Uuid;

use super::bar_order::BarTab;
use super::tab_chrome::page_tab_menu;
use super::{Workspace, tab_close};

/// How long leaving waits for a stopped schema change to say what is left.
const STOP_WAIT: Duration = Duration::from_secs(5);
const STOP_STEP: Duration = Duration::from_millis(50);

/// What a merge did to the Edit schema tabs, for its Undo.
pub(super) struct MovedEdits {
    /// The tabs that moved, by their ids on the kept connection.
    moved: Vec<EntityId>,
    /// Tabs without a draft that went: whether the kept one's, and the table.
    went: Vec<(bool, SharedString, SharedString)>,
}

impl Workspace {
    /// Every Edit schema tab, on any connection, in the order they opened.
    pub fn edit_tabs(&self) -> Vec<Entity<EditSchemaTab>> {
        self.edits.iter().map(|(_, t)| t.clone()).collect()
    }

    pub(crate) fn edits_of(&self, connection: Uuid) -> Vec<Entity<EditSchemaTab>> {
        self.edits.iter().filter(|(c, _)| *c == connection).map(|(_, t)| t.clone()).collect()
    }

    /// The Edit schema tab in front of the connection in front, if one is.
    pub fn front_edit(&self) -> Option<Entity<EditSchemaTab>> {
        let id = self.conns.front_other()?;
        self.edits.iter().find(|(_, t)| t.entity_id().as_u64() == id).map(|(_, t)| t.clone())
    }

    /// The tab of the table `schema.name`, if one is open. A table not
    /// created yet has no tab to be found by.
    pub(super) fn find_edit_tab(&self, connection: Uuid, schema: &str, name: &str, cx: &gpui_kit::App) -> Option<Entity<EditSchemaTab>> {
        if name.is_empty() {
            return None;
        }
        self.edits_of(connection).into_iter().find(|t| {
            let t = t.read(cx);
            t.schema().as_ref() == schema && t.name().as_ref() == name
        })
    }

    /// Whether `schema.name` is a table as far as the catalog knows (a view
    /// has no Edit schema).
    pub(crate) fn is_a_table(&self, connection: Uuid, schema: &str, name: &str, cx: &gpui_kit::App) -> bool {
        SchemaCatalog::global(cx)
            .read(cx)
            .snapshot(connection)
            .and_then(|s| s.find(schema, name).map(|o| o.kind))
            .is_none_or(|kind| kind == jnana_db::ObjectKind::Table)
    }

    /// Brings the table's Edit schema tab to the front, opening it when there
    /// is none; `column`: the line to select.
    pub fn open_edit_schema(
        &mut self,
        connection: Uuid,
        schema: SharedString,
        name: SharedString,
        column: Option<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ConnectionRegistry::global(cx).read(cx).profile(connection).is_none() || !self.is_a_table(connection, &schema, &name, cx) {
            return;
        }
        self.arrive_at(connection, window, cx);
        let tab = match self.find_edit_tab(connection, &schema, &name, cx) {
            Some(tab) => {
                self.select_edit(&tab, window, cx);
                tab
            }
            None => {
                let tab = self.make_edit_tab(connection, schema, Some(name), window, cx);
                self.add_edit_tab(connection, tab.clone(), true, window, cx);
                tab
            }
        };
        if let Some(column) = column {
            tab.update(cx, |tab, cx| tab.select_column(column, cx));
        }
    }

    /// The same page for a table to be created: always a new tab. `schema`:
    /// the connection's own when not said.
    pub fn open_new_table(&mut self, connection: Uuid, schema: Option<SharedString>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(schema) = schema.filter(|s| !s.is_empty()).or_else(|| self.own_schema(connection, cx)) else { return };
        self.arrive_at(connection, window, cx);
        let tab = self.make_edit_tab(connection, schema, None, window, cx);
        self.add_edit_tab(connection, tab, true, window, cx);
    }

    /// The schema `connection` is in: its session's, else the one it opens in.
    pub(crate) fn own_schema(&self, connection: Uuid, cx: &gpui_kit::App) -> Option<SharedString> {
        let registry = ConnectionRegistry::global(cx).read(cx);
        let profile = registry.profile(connection)?;
        let key = registry.primary(connection).unwrap_or(jnana_connections::SessionKey::first(connection));
        Some(registry.current_schema(key).unwrap_or_else(|| crate::agents::default_schema(profile).into()))
    }

    /// "Edit schema" of the table tab or schema tab in front.
    pub(super) fn edit_schema_of_front(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((connection, target)) = self.front_table(cx) else { return };
        self.open_edit_schema(connection, target.schema().clone(), target.name().clone(), None, window, cx);
    }

    /// The table of the table, schema or Edit schema tab in front.
    pub(crate) fn front_table(&self, cx: &gpui_kit::App) -> Option<(Uuid, TableTarget)> {
        let connection = self.conns.active_id()?;
        if let Some(tab) = self.front_schema() {
            let tab = tab.read(cx);
            return Some((connection, TableTarget::new(tab.schema().clone(), tab.name().clone())));
        }
        if let Some(tab) = self.front_edit() {
            let tab = tab.read(cx);
            return (!tab.is_new_table()).then(|| (connection, TableTarget::new(tab.schema().clone(), tab.name().clone())));
        }
        let tab = self.front_query()?;
        let target = tab.read(cx).table_target()?.clone();
        Some((connection, target))
    }

    fn arrive_at(&mut self, connection: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_start_page(cx);
        self.open_conn_tab(connection, window, cx);
        ConnectionRegistry::global(cx).update(cx, |c, cx| c.set_active(connection, cx));
    }

    /// `name`: `None` for a table to be created.
    pub(super) fn make_edit_tab(
        &mut self,
        connection: Uuid,
        schema: SharedString,
        name: Option<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<EditSchemaTab> {
        let tab = cx.new(|cx| match name.filter(|n| !n.is_empty()) {
            Some(name) => EditSchemaTab::new(connection, schema, name, window, cx),
            None => EditSchemaTab::new_table(connection, schema, window, cx),
        });
        let share = self.split_share.clone();
        tab.update(cx, |t, cx| t.set_split_share(share, cx));
        // The panel's head counts what the page says.
        cx.observe(&tab, |_, _, cx| cx.notify()).detach();
        let subscription = cx.subscribe_in(&tab, window, |this, tab, event: &EditSchemaEvent, window, cx| {
            let (connection, schema, name) = {
                let tab = tab.read(cx);
                (tab.connection(), tab.schema().clone(), tab.name().clone())
            };
            match event {
                // Its title and the draft the session keeps.
                EditSchemaEvent::DraftChanged => {
                    this.persist_session(cx);
                    cx.notify();
                }
                EditSchemaEvent::TableChanged { was } => this.on_table_changed(tab, was.clone(), window, cx),
                EditSchemaEvent::ShowSchema => this.open_schema_tab(connection, schema, name, window, cx),
                EditSchemaEvent::ShowRows { filter } => this.show_rows_of(connection, schema, name, filter.clone(), window, cx),
                EditSchemaEvent::ShowRuns => this.open_page_panel(tab.entity_id(), cx),
            }
        });
        self.edit_subscriptions.insert(tab.entity_id(), subscription);
        tab
    }

    /// Puts `tab` last in `connection`'s bar, in front when `front`.
    pub(super) fn add_edit_tab(&mut self, connection: Uuid, tab: Entity<EditSchemaTab>, front: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.edits.push((connection, tab.clone()));
        self.place_in_bar(connection, tab.entity_id());
        self.dismiss_closed_note(cx);
        if front {
            self.leave_start_page(cx);
            self.conns.show_other(connection, tab.entity_id().as_u64());
            self.focus_front(window, cx);
        }
        self.persist_session(cx);
        cx.notify();
    }

    pub(super) fn select_edit(&mut self, tab: &Entity<EditSchemaTab>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(connection) = self.edits.iter().find(|(_, t)| t == tab).map(|(c, _)| *c) else { return };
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

    /// Brings the tab with entity id `id` forward when it is an Edit schema
    /// tab; whether it was one.
    pub(super) fn show_edit(&mut self, id: EntityId, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(tab) = self.edits.iter().find(|(_, t)| t.entity_id() == id).map(|(_, t)| t.clone()) else { return false };
        self.select_edit(&tab, window, cx);
        true
    }

    /// "Show those rows", "Show rows": the table's own tab; with a condition,
    /// a query of the rows that meet it (a table tab's filters can't say one).
    fn show_rows_of(&mut self, connection: Uuid, schema: SharedString, name: SharedString, filter: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if name.is_empty() {
            return;
        }
        let Some(filter) = filter else {
            self.open_table(connection, schema, name, window, cx);
            return;
        };
        let Some(engine) = ConnectionRegistry::global(cx).read(cx).profile(connection).map(|p| p.engine) else { return };
        let table = format!("{}.{}", jnana_db::sql::quote_ident(&schema, engine), jnana_db::sql::quote_ident(&name, engine));
        self.open_sql_on(connection, format!("SELECT *\nFROM {table}\nWHERE {filter}"), true, window, cx);
    }

    /// ⌘W and the tab's ×: with a draft it asks first; while its statements
    /// run it stays, and says why.
    pub(super) fn request_close_edit(&mut self, tab: &Entity<EditSchemaTab>, window: &mut Window, cx: &mut Context<Self>) {
        self.close_edit_tabs(vec![tab.clone()], window, cx);
    }

    /// Closes `tabs` in turn; "Keep editing" stops at that one.
    pub(super) fn close_edit_tabs(&mut self, tabs: Vec<Entity<EditSchemaTab>>, window: &mut Window, cx: &mut Context<Self>) {
        self.close_edit_tabs_back_to(tabs, None, window, cx);
    }

    /// [`Self::close_edit_tabs`], then `back` in front once all are through
    /// (a question brings its own tab forward).
    pub(super) fn close_edit_tabs_back_to(
        &mut self,
        mut tabs: Vec<Entity<EditSchemaTab>>,
        back: Option<BarTab>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        while !tabs.is_empty() {
            let tab = tabs.remove(0);
            if !self.edits.iter().any(|(_, t)| *t == tab) {
                continue;
            }
            if tab.read(cx).is_applying() {
                let words = format!("{} is being changed: the tab closes once it is done or stopped.", tab.read(cx).title());
                self.show_note(&words, window, cx);
                continue;
            }
            let Some(question) = tab.read(cx).close_question() else {
                self.close_edit(&tab, window, cx);
                continue;
            };
            // What would be discarded is in sight while asked.
            self.select_edit(&tab, window, cx);
            let this = cx.entity().downgrade();
            let width = rems(28.).to_pixels(window.rem_size());
            window.open_dialog(cx, move |dialog, _, _| {
                let (this, tab, rest, back) = (this.clone(), tab.clone(), tabs.clone(), back.clone());
                let card = ActionCard::dialog("edit-discard", question.clone())
                    .quiet("Keep editing")
                    .on_quiet(|_, window, cx| window.close_dialog(cx))
                    .primary("Discard")
                    .on_primary(move |_, window, cx| {
                        window.close_dialog(cx);
                        let (tab, rest, back) = (tab.clone(), rest.clone(), back.clone());
                        _ = this.update(cx, |this, cx| {
                            this.close_edit(&tab, window, cx);
                            this.close_edit_tabs_back_to(rest, back, window, cx);
                        });
                    });
                dialog.w(width).p_0().close_button(false).bg(transparent_black()).border_0().shadow_none().child(card)
            });
            return;
        }
        if let Some(back) = back {
            self.bring_tab_forward(&back, window, cx);
        }
    }

    fn close_edit(&mut self, tab: &Entity<EditSchemaTab>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.edits.iter().any(|(_, t)| t == tab) {
            return;
        }
        self.note_closed_edit(tab, cx);
        log::info!("tab closed: edit schema tab \u{201C}{}\u{201D}", tab.read(cx).title());
        let next = self.next_front_after_close(tab.entity_id());
        self.forget_edit(tab.entity_id());
        self.bring_forward_after_close(next, window, cx);
        self.persist_session(cx);
        self.focus_front(window, cx);
        cx.notify();
    }

    pub(super) fn forget_edit(&mut self, id: EntityId) {
        self.edits.retain(|(_, t)| t.entity_id() != id);
        self.edit_subscriptions.remove(&id);
        self.page_opened.remove(&id);
        self.forget_in_bar(id);
        self.conns.clear_other(id.as_u64());
        self.nav.remove(id);
    }

    /// Takes every Edit schema tab of `connection`, as its tab closes (their
    /// drafts are remembered with the connection's tabs).
    pub(super) fn drop_edits(&mut self, connection: Uuid) {
        for tab in self.edits_of(connection) {
            self.forget_edit(tab.entity_id());
        }
    }

    /// The same table and draft on `to`, where the old tab stood.
    fn rehome_edit(&mut self, tab: &Entity<EditSchemaTab>, to: Uuid, window: &mut Window, cx: &mut Context<Self>) -> EntityId {
        let (schema, name, draft) = {
            let tab = tab.read(cx);
            (tab.schema().clone(), tab.name().clone(), tab.draft_to_save())
        };
        let new = self.make_edit_tab(to, schema, Some(name), window, cx);
        if let Some(draft) = draft {
            new.update(cx, |t, cx| t.set_kept_draft(&draft, cx));
        }
        let (old, id) = (tab.entity_id(), new.entity_id());
        if let Some(entry) = self.edits.iter_mut().find(|(_, t)| t == tab) {
            *entry = (to, new);
        }
        self.edit_subscriptions.remove(&old);
        if self.page_opened.remove(&old) {
            self.page_opened.insert(id);
        }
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

    /// A merge (phase 15c): `from`'s Edit schema tabs go to `to`. Where both
    /// have a table's tab, one without a draft goes; two drafts both stay.
    /// What Undo needs, and the new id of each tab by its old one.
    pub(super) fn merge_edits(&mut self, from: Uuid, to: Uuid, window: &mut Window, cx: &mut Context<Self>) -> (MovedEdits, HashMap<EntityId, EntityId>) {
        let mut ids = HashMap::new();
        let mut went = Vec::new();
        for tab in self.edits_of(from) {
            let (schema, name, has_draft) = {
                let t = tab.read(cx);
                (t.schema().clone(), t.name().clone(), t.draft_to_save().is_some())
            };
            let old = tab.entity_id();
            match self.find_edit_tab(to, &schema, &name, cx) {
                Some(there) if !has_draft => {
                    let front = self.conns.get(to).is_some_and(|c| c.other_front == Some(old.as_u64()));
                    self.forget_edit(old);
                    if front {
                        self.conns.set_other_front(to, there.entity_id().as_u64());
                    }
                    went.push((false, schema, name));
                    continue;
                }
                Some(there) if there.read(cx).draft_to_save().is_none() => {
                    self.forget_edit(there.entity_id());
                    went.push((true, schema, name));
                }
                _ => {}
            }
            ids.insert(old, self.rehome_edit(&tab, to, window, cx));
        }
        (MovedEdits { moved: ids.values().copied().collect(), went }, ids)
    }

    /// Undo of a merge: the tabs that moved and are still open go back, and
    /// those that went open again. The ids of `dropped`'s tabs.
    pub(super) fn unmerge_edits(&mut self, edits: &MovedEdits, kept: Uuid, dropped: Uuid, window: &mut Window, cx: &mut Context<Self>) -> Vec<EntityId> {
        let mut back = Vec::new();
        for id in &edits.moved {
            if let Some(tab) = self.edits.iter().find(|(_, t)| t.entity_id() == *id).map(|(_, t)| t.clone()) {
                back.push(self.rehome_edit(&tab, dropped, window, cx));
            }
        }
        for (was_kept, schema, name) in &edits.went {
            let connection = if *was_kept { kept } else { dropped };
            if self.find_edit_tab(connection, schema, name, cx).is_none() {
                let tab = self.make_edit_tab(connection, schema.clone(), Some(name.clone()), window, cx);
                self.add_edit_tab(connection, tab, false, window, cx);
            }
        }
        back
    }

    /// Something ran, or may have: what shows the table reads it again, its
    /// tabs take its new name, and there stays one tab of each for it.
    fn on_table_changed(&mut self, tab: &Entity<EditSchemaTab>, was: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        let (connection, schema, name) = {
            let t = tab.read(cx);
            (t.connection(), t.schema().clone(), t.name().clone())
        };
        let renamed = !was.is_empty() && was != name;
        // The panel's tree and Table details read with the catalog; the keys
        // with their own store.
        SchemaCatalog::global(cx).update(cx, |c, cx| c.reload(connection, cx));
        ForeignKeys::global(cx).update(cx, |k, cx| k.forget(connection, cx));
        if renamed || was.is_empty() {
            let others: Vec<EntityId> = self
                .edits_of(connection)
                .into_iter()
                .filter(|t| t != tab)
                .filter(|t| {
                    let t = t.read(cx);
                    *t.schema() == schema && *t.name() == name && t.draft_to_save().is_none()
                })
                .map(|t| t.entity_id())
                .collect();
            for id in others {
                self.forget_edit(id);
            }
        }
        let old = if renamed { was } else { name.clone() };
        if let Some(schema_tab) = self.find_schema_tab(connection, &schema, &old, cx) {
            if !renamed {
                schema_tab.update(cx, |t, cx| t.refresh(cx));
            } else if self.find_schema_tab(connection, &schema, &name, cx).is_some() {
                self.forget_schema(schema_tab.entity_id());
            } else {
                self.retarget_schema(&schema_tab, connection, name.clone(), window, cx);
            }
        }
        self.reread_table_tabs(connection, TableTarget::new(schema, old), name, window, cx);
        self.persist_session(cx);
        cx.notify();
    }

    /// The table tabs of `old` run their table query again when next shown;
    /// after a rename they take the new name, where they stood. One with
    /// edits not committed, or running, is left as it is.
    fn reread_table_tabs(&mut self, connection: Uuid, old: TableTarget, name: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        let tabs: Vec<Entity<QueryTab>> = self
            .conns
            .get(connection)
            .map(|c| c.all().filter(|q| q.read(cx).home_target() == Some(&old)).cloned().collect())
            .unwrap_or_default();
        for q in tabs {
            if q.read(cx).has_unapplied_edits(cx) || q.read(cx).is_running() {
                continue;
            }
            // Nor one whose script can't take what was typed: it is written
            // now, or the tab stays with its text.
            if name != *old.name() && (q.update(cx, |q, cx| q.save_for_close(cx)).is_some() || q.read(cx).gone_with_text(cx)) {
                continue;
            }
            if name == *old.name() {
                q.update(cx, |q, _| q.run_when_shown());
                continue;
            }
            let target = TableTarget::new(old.schema().clone(), name.clone());
            let at = self.bar_tabs(connection).iter().position(|t| t.entity_id() == q.entity_id()).unwrap_or(usize::MAX);
            if self.find_table_tab(connection, &target, cx).is_none() {
                let front = self.conns.get(connection).and_then(|c| c.other_front);
                let new = cx.new(|cx| QueryTab::new_table(connection, target, window, cx));
                self.add_tab(connection, new.clone(), window, cx);
                if let Some(front) = front {
                    self.conns.set_other_front(connection, front);
                }
                self.place_in_bar_at(connection, new.entity_id(), at);
            }
            if let Some(removed) = self.conns.remove_query(&q) {
                self.forget_in_bar(q.entity_id());
                self.drop_queries(&[removed], cx);
            }
        }
    }

    /// The tabs whose statements run now, of `connection` or of any.
    pub(super) fn applying_edits(&self, connection: Option<Uuid>, cx: &gpui_kit::App) -> Vec<Entity<EditSchemaTab>> {
        self.edits
            .iter()
            .filter(|(c, t)| connection.is_none_or(|id| *c == id) && t.read(cx).is_applying())
            .map(|(_, t)| t.clone())
            .collect()
    }

    /// What a card says of `tab`'s run: what is being changed, and what
    /// stopping it means.
    pub(super) fn applying_words(tab: &Entity<EditSchemaTab>, cx: &gpui_kit::App) -> (String, &'static str) {
        let tab = tab.read(cx);
        let stopping = if tab.all_or_nothing() { "Stopping undoes it all." } else { "What has already run stays; the rest won\u{2019}t run." };
        (format!("{} is being changed", tab.title()), stopping)
    }

    /// Stops the runs of `tabs`, waits for each to say what is left (at most
    /// [`STOP_WAIT`]; the draft is kept as it stands either way, and read
    /// against the table when next opened), then `then`.
    pub(super) fn stop_applying_then(
        &mut self,
        tabs: Vec<Entity<EditSchemaTab>>,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        if tabs.is_empty() {
            then(self, window, cx);
            return;
        }
        for tab in &tabs {
            tab.update(cx, |t, cx| t.stop(cx));
        }
        cx.spawn_in(window, async move |this, cx| {
            let mut waited = Duration::ZERO;
            while waited < STOP_WAIT && this.update(cx, |_, cx| tabs.iter().any(|t| t.read(cx).is_applying())).unwrap_or(false) {
                cx.background_executor().timer(STOP_STEP).await;
                waited += STOP_STEP;
            }
            _ = this.update_in(cx, |this, window, cx| then(this, window, cx));
        })
        .detach();
    }

    /// The Edit schema tabs of `connection` for its strip, as the schema
    /// tabs are drawn, with the pencil.
    pub(super) fn render_edit_tabs(
        &self,
        connection: Uuid,
        line: gpui_kit::Hsla,
        labels: &HashMap<EntityId, SharedString>,
        cx: &mut Context<Self>,
    ) -> Vec<Tab> {
        let front = self.conns.front_other().filter(|_| !self.start_page_open());
        let cover = cx.theme().title_bar;
        self.edits_of(connection)
            .into_iter()
            .map(|tab| {
                let (title, full, schema) = {
                    let t = tab.read(cx);
                    (t.title(), t.full_title(), t.schema().clone())
                };
                let label = labels.get(&tab.entity_id()).cloned().unwrap_or_else(|| title.clone());
                let tip: SharedString = format!("{title}\n{schema} · edit schema tab").into();
                let group: SharedString = format!("edit-tab-{}", tab.entity_id()).into();
                let is_front = front == Some(tab.entity_id().as_u64());
                let close = tab.clone();
                let (id, workspace) = (tab.entity_id(), cx.entity().downgrade());
                Tab::new()
                    .group(group.clone())
                    .child(jnana_ui::tab_label(label))
                    .child(jnana_ui::tab_title_mark(None))
                    .aria_label(full)
                    .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
                    .prefix(jnana_ui::tab_prefix(jnana_ui::tab_kind_icon(AppIcon::Write, jnana_ui::TabKind::Schema, is_front, cx)))
                    .suffix(jnana_ui::tab_suffix(
                        h_flex().items_center().when(is_front, |row| row.child(page_tab_menu(id, workspace))).child(tab_close(
                            group,
                            is_front,
                            false,
                            cover,
                            Button::new(("close-edit", tab.entity_id().as_u64()))
                                .accessibility_label("Close tab")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    log::info!("tab close asked: the edit schema tab's \u{00D7} button");
                                    this.request_close_edit(&close, window, cx)
                                })),
                        )),
                        is_front.then_some(line),
                    ))
            })
            .collect()
    }
}
