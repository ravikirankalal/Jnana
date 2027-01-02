//! What the schema tab draws: its path row, what has to be said (reading,
//! failed, gone, not connected), and the map, which fills the rest of the tab,
//! or the list where the user chose it.
//!
//! Not here: the list's rows (`list`), how the map looks and is moved about in
//! (`jnana_ui::system::SchemaMap`), what the keys do (`tab`).

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Context, Focusable as _, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _, Window, div, rems,
};
use jnana_connections::{ConnectionRegistry, ForeignKeys, Known, SchemaCatalog};
use jnana_db::{ColumnInfo, ObjectKind};
use jnana_ui::AppIcon;
use jnana_ui::system::{
    Caption, EmptyState, ErrorNote, IconButton, LoadingRow, MapColumn, MapRead, MapRelation, MapTable, PanelFilterField, SchemaMap,
};

use crate::arrange::{Related, Relations};
use crate::tab::{SchemaTab, SchemaTabEvent};

/// What a `MapTable` was made from. None of it changes in place: whatever is
/// read or arranged again is another `Arc` or `Rc`, and these are held.
pub(crate) struct MadeFrom {
    columns: Option<Arc<Vec<ColumnInfo>>>,
    neighbours: Vec<Arc<HashMap<String, Vec<ColumnInfo>>>>,
    relations: Rc<Relations>,
    read: MapRead,
}

impl MadeFrom {
    fn same(&self, other: &Self) -> bool {
        let columns = match (&self.columns, &other.columns) {
            (Some(one), Some(other)) => Arc::ptr_eq(one, other),
            (one, other) => one.is_none() && other.is_none(),
        };
        columns
            && self.neighbours.len() == other.neighbours.len()
            && self.neighbours.iter().zip(&other.neighbours).all(|(one, other)| Arc::ptr_eq(one, other))
            && Rc::ptr_eq(&self.relations, &other.relations)
            && self.read == other.read
    }
}

impl SchemaTab {
    /// How far the keys have been read: never `Done` until both ways are.
    pub(crate) fn keys_read(&self) -> MapRead {
        if self.facts.out.is_some() && self.facts.into_all {
            MapRead::Done
        } else if self.facts.keys_error.is_some() {
            MapRead::Failed
        } else {
            MapRead::Reading
        }
    }

    /// All that is known, for the map: made again only when some of it is
    /// other than last time, so moving about in the map costs nothing here.
    fn map_table(&mut self, cx: &mut Context<Self>) -> Rc<MapTable> {
        let from = MadeFrom {
            columns: self.facts.columns.value.clone(),
            neighbours: self.facts.neighbours.values().filter_map(|read| read.value.clone()).collect(),
            relations: self.relations.clone(),
            read: self.keys_read(),
        };
        if let Some((last, table)) = &self.made
            && last.same(&from)
        {
            return table.clone();
        }
        let table = Rc::new(self.make_table(cx));
        self.made = Some((from, table.clone()));
        table
    }

    fn make_table(&self, cx: &mut Context<Self>) -> MapTable {
        let connection = self.connection();
        let keys = ForeignKeys::global(cx);
        let keys = keys.read(cx);
        let neighbour = |related: &Related, drawn: bool| {
            let mut relation = MapRelation::new(related.words.clone()).id(related.id());
            let (schema, table) = (&related.table.0, &related.table.1);
            let columns = self.facts.neighbours.get(schema).and_then(|r| r.value.as_ref()).and_then(|tables| tables.get(table));
            // Past the places of the map, a table is only counted.
            if let Some(columns) = columns.filter(|_| drawn) {
                let holding: Vec<String> = match keys.out_of(connection, schema, table) {
                    Known::Known(out) => out.iter().flat_map(|k| k.from_cols.clone()).collect(),
                    _ => Vec::new(),
                };
                relation = relation.columns(columns.iter().map(|c| {
                    let column = MapColumn::new(c.name.clone(), c.data_type.clone());
                    let column = if c.primary_key { column.primary() } else { column };
                    if c.foreign_key || holding.contains(&c.name) { column.foreign() } else { column }
                }));
            }
            related.keys.iter().fold(relation, |r, (from, to)| r.key(from.clone(), to.clone()))
        };
        let columns = self.facts.columns.value.iter().flat_map(|c| c.iter()).map(|c| {
            let column = MapColumn::new(c.name.clone(), c.data_type.clone());
            let column = if c.primary_key { column.primary() } else { column };
            if c.foreign_key { column.foreign() } else { column }
        });
        let mut map = MapTable::new(self.name().clone()).columns(columns).relations_read(self.keys_read());
        let (out, into) = MapTable::drawn_of(self.relations.out.len(), self.relations.into.len());
        for (at, related) in self.relations.out.iter().enumerate() {
            map = map.points_to(neighbour(related, at < out));
        }
        for (at, related) in self.relations.into.iter().enumerate() {
            map = map.pointed_to_by(neighbour(related, at < into));
        }
        for (from, to) in &self.relations.itself {
            map = map.points_to_itself(from.clone(), to.clone());
        }
        map
    }

    fn map(&mut self, cx: &mut Context<Self>) -> SchemaMap {
        let mut map = SchemaMap::new("schema-map", self.map_table(cx)).kept_in(&self.place);
        let matches = self.matches(cx);
        if let Some((name, _)) = matches.get(self.found % matches.len().max(1)) {
            map = map.finding(name.clone());
        }
        let (open, more) = (cx.weak_entity(), cx.weak_entity());
        map.on_open(move |table, _, cx| _ = open.update(cx, |this, cx| this.open(table, cx)))
            .on_more(move |side, _, cx| _ = more.update(cx, |this, cx| this.list_at(side, cx)))
    }

    fn connection_name(&self, cx: &App) -> SharedString {
        ConnectionRegistry::global(cx)
            .read(cx)
            .profile(self.connection())
            .map(|p| SharedString::from(p.display_name()))
            .unwrap_or_else(|| "The connection".into())
    }

    /// Whether the objects last read say this is a view.
    fn is_view(&self, cx: &App) -> bool {
        SchemaCatalog::global(cx).read(cx).snapshot(self.connection()).is_some_and(|snapshot| {
            let (schema, name): (&str, &str) = (self.schema(), self.name());
            let found = snapshot.objects.iter().find(|object| object.schema == schema && object.name == name);
            found.is_some_and(|object| object.kind != ObjectKind::Table)
        })
    }

    /// "shop / public /", as a table tab's path says it.
    fn path(&self, cx: &App) -> SharedString {
        let mut parts: Vec<String> = Vec::new();
        if let Some(profile) = ConnectionRegistry::global(cx).read(cx).profile(self.connection()) {
            let name = profile.display_name();
            let database_is_schema = self.schema().eq_ignore_ascii_case(&profile.database);
            parts.push(name.clone());
            if !profile.database.is_empty() && profile.database != name && !database_is_schema {
                parts.push(profile.database.clone());
            }
        }
        if !self.schema().is_empty() {
            parts.push(self.schema().to_string());
        }
        format!("{} /", parts.join(" / ")).into()
    }

    fn path_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let list = self.as_list;
        let theme = cx.theme();
        let (border, muted) = (theme.border, theme.muted_foreground);
        let finding = self.find.read(cx).is_open(cx);
        let other = if list {
            IconButton::in_bar("schema-as-map", AppIcon::SchemaMap, "Show as a map")
        } else {
            IconButton::in_bar("schema-as-list", AppIcon::TabList, "Show as a list")
        };
        h_flex()
            .flex_none()
            .w_full()
            .h(jnana_ui::BAR_HEIGHT)
            .px_3()
            .gap_1()
            .items_center()
            .border_b_1()
            .border_color(border)
            .text_xs()
            .child(Label::new(self.path(cx)).id("schema-path").text_color(muted))
            .child(Label::new(self.name().clone()).id("schema-path-table"))
            .child(div().flex_1())
            .children(finding.then(|| div().w(rems(16.)).child(PanelFilterField::new("schema-find-field", &self.find))))
            .child(
                IconButton::in_bar("schema-find", AppIcon::Search, "Find a column")
                    .on_click(cx.listener(|this, _, window, cx| this.open_find(window, cx))),
            )
            .child(other.on_click(cx.listener(move |this, _, _, cx| this.set_list(!list, cx))))
            // A view is a query: it is not edited here.
            .children((!self.is_view(cx)).then(|| {
                IconButton::in_bar("schema-edit", AppIcon::Write, "Edit schema")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(SchemaTabEvent::EditSchema)))
            }))
            .child(IconButton::in_bar("schema-show-rows", AppIcon::Table, "Show rows").on_click(cx.listener(|this, _, _, cx| this.show_rows(cx))))
            .into_any_element()
    }

    /// What has to be said over what is drawn: the latest is never passed off
    /// for read when it wasn't.
    fn notes(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut notes: Vec<AnyElement> = Vec::new();
        let connection = self.connection();
        let lost = ConnectionRegistry::global(cx).read(cx).connection_lost(connection);
        let retry = |note: ErrorNote, cx: &mut Context<Self>| note.fix("Try again", cx.listener(|this, _, _, cx| this.refresh(cx))).into_any_element();
        if lost {
            notes.push(Caption::new("schema-lost", "The connection was lost: shown as last read.").into_any_element());
        } else if !self.can_read(cx) {
            notes.push(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(Caption::new("schema-offline", "Not connected: shown as last read."))
                    .child(IconButton::labelled("schema-reconnect", AppIcon::Connections, "Connect").on_click(cx.listener(|this, _, _, cx| this.connect(cx))))
                    .into_any_element(),
            );
        }
        if let Some(why) = &self.facts.columns.error {
            let title = format!("Couldn’t read {} again: shown as last read", self.name());
            notes.push(retry(ErrorNote::new("schema-columns-stale", title).body(why.clone()), cx));
        }
        match self.keys_read() {
            MapRead::Reading if self.can_read(cx) => {
                let words = if self.facts.out.is_some() { "Looking in other schemas…" } else { "Reading the keys…" };
                notes.push(LoadingRow::new(words).id("schema-reading-keys").into_any_element());
            }
            MapRead::Reading => {}
            _ => {
                if let Some(why) = &self.facts.keys_error {
                    notes.push(retry(ErrorNote::new("schema-keys-failed", "Couldn’t read the keys").body(why.clone()), cx));
                }
            }
        }
        if let Some(why) = self.facts.neighbours.values().find_map(|r| r.error.as_ref()) {
            notes.push(retry(ErrorNote::new("schema-neighbours-failed", "Couldn’t read the related tables’ columns").body(why.clone()), cx));
        }
        if let Some(query) = self.query(cx)
            && self.matches(cx).is_empty()
        {
            let words = format!("No column of {} has “{query}” in its name.", self.name());
            notes.push(Caption::new("schema-no-match", words).into_any_element());
        }
        notes
    }

    /// What stands in place of everything while there are no columns to draw.
    fn instead(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let name = self.name().clone();
        let state = match &self.facts.columns.value {
            Some(columns) if columns.is_empty() => {
                let database = ConnectionRegistry::global(cx).read(cx).profile(self.connection()).map(|p| p.database.clone()).unwrap_or_default();
                let place: Vec<&str> = [database.as_str(), self.schema()].into_iter().filter(|p| !p.is_empty()).collect();
                let title = match place.join(".") {
                    place if place.is_empty() => format!("{name} is gone"),
                    place => format!("{name} is no longer in {place}"),
                };
                EmptyState::new("schema-gone", AppIcon::SchemaMap, title)
                    .description(format!("It was dropped or renamed. The tab stays bound to {name} and shows it again if it comes back."))
                    .action("schema-look-again", "Try again", cx.listener(|this, _, _, cx| this.refresh(cx)))
                    .into_any_element()
            }
            Some(_) => return None,
            None if !self.drawn => LoadingRow::new(format!("Reading {name}…")).id("schema-reading").into_any_element(),
            None if ConnectionRegistry::global(cx).read(cx).connection_lost(self.connection()) => {
                EmptyState::new("schema-unreadable", AppIcon::SchemaMap, "The connection was lost")
                    .description(format!("{name} is read when {} is back.", self.connection_name(cx)))
                    .into_any_element()
            }
            None if !self.can_read(cx) => {
                let connection = self.connection_name(cx);
                EmptyState::new("schema-unreadable", AppIcon::SchemaMap, format!("{connection} isn’t connected"))
                    .description(format!("Connect to read {name}."))
                    .action("schema-connect", "Connect", cx.listener(|this, _, _, cx| this.connect(cx)))
                    .into_any_element()
            }
            None => match &self.facts.columns.error {
                Some(why) => div()
                    .max_w(rems(48.))
                    .child(
                        ErrorNote::new("schema-failed", format!("Couldn’t read {name}"))
                            .body(why.clone())
                            .fix("Try again", cx.listener(|this, _, _, cx| this.refresh(cx))),
                    )
                    .into_any_element(),
                None => LoadingRow::new(format!("Reading {name}…")).id("schema-reading").into_any_element(),
            },
        };
        Some(v_flex().size_full().items_center().justify_center().p_4().child(state).into_any_element())
    }
}

impl Render for SchemaTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Read on the first draw: a tab restored behind another costs nothing.
        if !self.drawn {
            self.drawn = true;
            cx.defer_in(window, |this, _, cx| this.start(cx));
        }
        let path = self.path_row(cx);
        let (notes, body) = match self.instead(cx) {
            Some(state) => (Vec::new(), state),
            // The map fills the tab, whatever its size.
            None if !self.as_list => (self.notes(cx), self.map(cx).into_any_element()),
            None => (self.notes(cx), self.render_list(cx)),
        };
        v_flex()
            .id("schema-tab")
            .test_support()
            .key_context("SchemaTab")
            .track_focus(&self.focus_handle(cx))
            .size_full()
            .bg(cx.theme().background)
            .on_key_down(cx.listener(Self::on_key))
            .child(path)
            .children((!notes.is_empty()).then(|| v_flex().flex_none().w_full().px_3().py_1().gap_1().children(notes)))
            .child(div().flex_1().min_h_0().child(body))
    }
}
