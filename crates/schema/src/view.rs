//! What the schema tab draws: its path row, what has to be said (reading,
//! failed, gone, not connected), and the map, or the list where the user chose
//! it or the tab is too narrow for the map.
//!
//! Not here: the list's rows (`list`), how the map looks
//! (`jnana_ui::system::SchemaMap`), what the keys do (`tab`).

use gpui_kit::base::{ElementExt as _, TestSupportExt as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Context, Focusable as _, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Window, div, rems,
};
use jnana_connections::{ConnectionRegistry, ForeignKeys, Known};
use jnana_ui::AppIcon;
use jnana_ui::system::{
    Caption, EmptyState, ErrorNote, IconButton, LoadingRow, MapColumn, MapRead, MapRelation, PanelFilterField, SchemaMap,
};

use crate::arrange::Related;
use crate::tab::SchemaTab;

/// The places a side of the map has: only the tables in them are drawn.
const PLACES: usize = 5;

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

    /// The map with all that is known.
    fn map(&self, cx: &mut Context<Self>) -> SchemaMap {
        let connection = self.connection();
        let keys = ForeignKeys::global(cx);
        let keys = keys.read(cx);
        let neighbour = |related: &Related, at: usize| {
            let mut relation = MapRelation::new(related.words.clone()).id(related.id());
            let (schema, table) = (&related.table.0, &related.table.1);
            let columns = self.facts.neighbours.get(schema).and_then(|r| r.value.as_ref()).and_then(|tables| tables.get(table));
            // Past the places drawn, a table is only counted.
            if let Some(columns) = columns.filter(|_| at < PLACES) {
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
        let mut map = SchemaMap::new("schema-map", self.name().clone()).columns(columns).relations_read(self.keys_read()).kept_in(&self.place);
        for (at, related) in self.relations.out.iter().enumerate() {
            map = map.points_to(neighbour(related, at));
        }
        for (at, related) in self.relations.into.iter().enumerate() {
            map = map.pointed_to_by(neighbour(related, at));
        }
        for (from, to) in &self.relations.itself {
            map = map.points_to_itself(from.clone(), to.clone());
        }
        let matches = self.matches(cx);
        if let Some(column) = matches.get(self.found % matches.len().max(1)) {
            map = map.finding(column.name.clone());
        }
        let (open, more) = (cx.weak_entity(), cx.weak_entity());
        map.on_open(move |table, _, cx| _ = open.update(cx, |this, cx| this.open(table, cx)))
            .on_more(move |side, _, cx| _ = more.update(cx, |this, cx| this.list_at(side, cx)))
    }

    /// Whether the tab is too narrow for `map` (false until it was drawn).
    fn narrow(&self, map: &SchemaMap, window: &Window) -> bool {
        self.width.is_some_and(|width| map.width().to_pixels(window.rem_size()) > width)
    }

    pub(crate) fn shows_list(&self, window: &Window, cx: &mut Context<Self>) -> bool {
        self.as_list || self.narrow(&self.map(cx), window)
    }

    fn connection_name(&self, cx: &App) -> SharedString {
        ConnectionRegistry::global(cx)
            .read(cx)
            .profile(self.connection())
            .map(|p| SharedString::from(p.display_name()))
            .unwrap_or_else(|| "The connection".into())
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

    fn path_row(&self, narrow: bool, cx: &mut Context<Self>) -> AnyElement {
        let list = self.as_list || narrow;
        let theme = cx.theme();
        let (border, muted) = (theme.border, theme.muted_foreground);
        let finding = self.find.read(cx).is_open(cx);
        let other = if list {
            let button = IconButton::in_bar("schema-as-map", AppIcon::SchemaMap, "Show as a map");
            if narrow { button.disabled_because("the tab is too narrow for the map") } else { button }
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
            .child(IconButton::in_bar("schema-show-rows", AppIcon::Table, "Show rows").on_click(cx.listener(|this, _, _, cx| this.show_rows(cx))))
            .into_any_element()
    }

    /// What has to be said over what is drawn: the latest is never passed off
    /// for read when it wasn't.
    fn notes(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut notes: Vec<AnyElement> = Vec::new();
        let connection = self.connection();
        let lost = ConnectionRegistry::global(cx).read(cx).is_lost(connection);
        let retry = |note: ErrorNote, cx: &mut Context<Self>| note.fix("Retry", cx.listener(|this, _, _, cx| this.refresh(cx))).into_any_element();
        if lost {
            notes.push(Caption::new("schema-lost", "The connection was lost: shown as last read.").into_any_element());
        } else if !self.can_read(cx) {
            notes.push(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(Caption::new("schema-offline", "Not connected: shown as last read."))
                    .child(IconButton::labelled("schema-reconnect", AppIcon::Refresh, "Connect").on_click(cx.listener(|this, _, _, cx| this.connect(cx))))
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
                    .action("schema-look-again", "Look again", cx.listener(|this, _, _, cx| this.refresh(cx)))
                    .into_any_element()
            }
            Some(_) => return None,
            None if !self.drawn => LoadingRow::new(format!("Reading {name}…")).id("schema-reading").into_any_element(),
            None if ConnectionRegistry::global(cx).read(cx).is_lost(self.connection()) => {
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
                            .fix("Retry", cx.listener(|this, _, _, cx| this.refresh(cx))),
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
        let instead = self.instead(cx);
        let map = instead.is_none().then(|| self.map(cx));
        let narrow = map.as_ref().is_some_and(|map| self.narrow(map, window));
        let path = self.path_row(narrow, cx);
        let (notes, body) = match (instead, map) {
            (Some(state), _) => (Vec::new(), state),
            (None, map) => {
                let notes = self.notes(cx);
                let body = if let Some(map) = map.filter(|_| !self.as_list && !narrow) {
                    div()
                        .id("schema-map-view")
                        .size_full()
                        .overflow_scroll()
                        .child(h_flex().w_full().justify_center().py_2().child(map))
                        .into_any_element()
                } else {
                    self.render_list(cx)
                };
                (notes, body)
            }
        };
        let me = cx.entity();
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
            .on_prepaint(move |bounds, window, cx| {
                me.update(cx, |this, _| {
                    if this.width != Some(bounds.size.width) {
                        this.width = Some(bounds.size.width);
                        // A notify while drawing brings no frame: the map or
                        // the list is chosen again with the next one.
                        let tab = me.entity_id();
                        window.on_next_frame(move |_, cx| cx.notify(tab));
                    }
                });
            })
    }
}
