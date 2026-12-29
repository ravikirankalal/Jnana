//! `SchemaTab`: the tab of one table for its whole life: what the window
//! makes, names, refreshes and hears from, and what the user does in it (the
//! map or the list, finding a column, the keys, opening a related table).
//!
//! Not here: reading (`read`), places (`arrange`), drawing (`view`, `list`).

use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::{
    AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, KeyDownEvent, ScrollHandle, SharedString, Subscription, Window,
};
use jnana_connections::{ConnectionRegistry, ForeignKeys};
use jnana_db::ColumnInfo;
use jnana_ui::system::{MapPlace, MapSide, MapTable, PanelFilter};
use uuid::Uuid;

use crate::arrange::{Places, Related, Relations};
use crate::read::Facts;
use crate::view::MadeFrom;

/// What the tab asks the window to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SchemaTabEvent {
    /// A related table's own schema tab.
    OpenSchema { schema: SharedString, name: SharedString },
    /// This table's table tab.
    ShowRows,
    /// This table's Edit schema tab.
    EditSchema,
}

/// A column's name and type.
pub(crate) type NameAndType = (SharedString, SharedString);

/// What was looked for, in which columns, and what was found.
struct Matched {
    query: String,
    columns: Arc<Vec<ColumnInfo>>,
    found: Rc<[NameAndType]>,
}

pub struct SchemaTab {
    connection: Uuid,
    schema: SharedString,
    name: SharedString,
    focus: FocusHandle,
    /// Drawn once: nothing is read before.
    pub(crate) drawn: bool,
    pub(crate) facts: Facts,
    /// Another `Rc` whenever they are arranged again.
    pub(crate) relations: Rc<Relations>,
    /// The map's table, and what it was made from.
    pub(crate) made: Option<(MadeFrom, Rc<MapTable>)>,
    pub(crate) places: Places,
    /// The user chose the list.
    pub(crate) as_list: bool,
    /// Where the user is in the map, kept while the tab is out of sight.
    pub(crate) place: Entity<MapPlace>,
    pub(crate) find: Entity<PanelFilter>,
    pub(crate) search: Entity<InputState>,
    /// Which of the columns that match is shown.
    pub(crate) found: usize,
    /// The last answer of `matches`.
    matched: Option<Matched>,
    /// The list's row the keyboard is on, and its scroll.
    pub(crate) picked: Option<usize>,
    pub(crate) scroll: ScrollHandle,
    /// The side the list opens at, at its next draw.
    pub(crate) reveal: Option<MapSide>,
    _subscriptions: [Subscription; 4],
}

impl EventEmitter<SchemaTabEvent> for SchemaTab {}

impl Focusable for SchemaTab {
    fn focus_handle(&self, _: &gpui_kit::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl SchemaTab {
    pub fn new(connection: Uuid, schema: SharedString, name: SharedString, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Find a column"));
        let find = cx.new(|cx| PanelFilter::new(search.clone(), window, cx));
        find.update(cx, |find, _| find.return_focus_to(focus.clone()));
        let place = cx.new(MapPlace::new);
        let registry = ConnectionRegistry::global(cx);
        let subscriptions = [
            cx.observe(&ForeignKeys::global(cx), |this, _, cx| this.keys_changed(cx)),
            cx.subscribe(&registry, |this, _, event, cx| this.connection_event(event, cx)),
            cx.observe(&place, |_, _, cx| cx.notify()),
            cx.subscribe(&search, |this, _, event: &InputEvent, cx| match event {
                InputEvent::Change => {
                    this.found = 0;
                    cx.notify();
                }
                // Enter goes on to the next column that matches.
                InputEvent::PressEnter { .. } => {
                    this.found += 1;
                    cx.notify();
                }
                _ => {}
            }),
        ];
        Self {
            connection,
            schema,
            name,
            focus,
            drawn: false,
            facts: Facts::default(),
            relations: Rc::default(),
            made: None,
            matched: None,
            places: Places::default(),
            as_list: false,
            place,
            find,
            search,
            found: 0,
            picked: None,
            scroll: ScrollHandle::new(),
            reveal: None,
            _subscriptions: subscriptions,
        }
    }

    pub fn connection(&self) -> Uuid {
        self.connection
    }

    pub fn schema(&self) -> &SharedString {
        &self.schema
    }

    pub fn name(&self) -> &SharedString {
        &self.name
    }

    /// "orders".
    pub fn title(&self) -> SharedString {
        self.name.clone()
    }

    /// "orders, schema": told apart from the table's rows.
    pub fn full_title(&self) -> SharedString {
        format!("{}, schema", self.name).into()
    }

    /// The window's Refresh: the keys and the columns are read again. Nothing
    /// for a tab never drawn, which reads when it is.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if !self.drawn {
            return;
        }
        let connection = self.connection;
        ForeignKeys::global(cx).update(cx, |keys, cx| keys.forget(connection, cx));
        self.read(true, cx);
    }

    pub(crate) fn connect(&mut self, cx: &mut Context<Self>) {
        let connection = self.connection;
        ConnectionRegistry::global(cx).update(cx, |c, cx| {
            c.send_again(connection);
            c.connect(connection, cx)
        });
    }

    pub(crate) fn open(&mut self, table: &SharedString, cx: &mut Context<Self>) {
        let found = self.relations.out.iter().chain(&self.relations.into).find(|r| r.id() == *table);
        if let Some(Related { table: (schema, name), .. }) = found {
            cx.emit(SchemaTabEvent::OpenSchema { schema: schema.clone().into(), name: name.clone().into() });
        }
    }

    pub(crate) fn show_rows(&mut self, cx: &mut Context<Self>) {
        cx.emit(SchemaTabEvent::ShowRows);
    }

    /// The other of the map and the list.
    pub(crate) fn set_list(&mut self, as_list: bool, cx: &mut Context<Self>) {
        self.as_list = as_list;
        self.picked = None;
        cx.notify();
    }

    /// The map's "more tables": the list, at that side.
    pub(crate) fn list_at(&mut self, side: MapSide, cx: &mut Context<Self>) {
        self.reveal = Some(side);
        self.set_list(true, cx);
    }

    pub(crate) fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find.update(cx, |find, cx| find.show(window, cx));
        cx.notify();
    }

    /// What is looked for, in lower case; `None` while nothing is.
    pub(crate) fn query(&self, cx: &gpui_kit::App) -> Option<String> {
        let typed = self.search.read(cx).value().trim().to_lowercase();
        (!typed.is_empty() && self.find.read(cx).is_open(cx)).then_some(typed)
    }

    /// The columns whose names hold what is looked for, with their types, in
    /// the table's order. Looked for again only for other words or columns.
    pub(crate) fn matches(&mut self, cx: &gpui_kit::App) -> Rc<[NameAndType]> {
        let (Some(query), Some(columns)) = (self.query(cx), &self.facts.columns.value) else { return Rc::default() };
        if let Some(last) = &self.matched
            && last.query == query
            && Arc::ptr_eq(&last.columns, columns)
        {
            return last.found.clone();
        }
        let matching = columns.iter().filter(|c| c.name.to_lowercase().contains(&query));
        let found: Rc<[NameAndType]> = matching.map(|c| (c.name.clone().into(), c.data_type.clone().into())).collect();
        self.matched = Some(Matched { query, columns: columns.clone(), found: found.clone() });
        found
    }

    pub(crate) fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keys = &event.keystroke;
        let held = keys.modifiers;
        if keys.key == "f" && held.secondary(cx) {
            cx.stop_propagation();
            self.open_find(window, cx);
            return;
        }
        // The find field has its own keys.
        if !self.focus.contains_focused(window, cx) || self.search.read(cx).focus_handle(cx).is_focused(window) {
            return;
        }
        // The map moves and zooms from anywhere in the tab.
        let map_shown = !self.as_list && self.facts.columns.value.as_ref().is_some_and(|columns| !columns.is_empty());
        if map_shown && self.place.update(cx, |place, cx| place.key(keys, cx)) {
            cx.stop_propagation();
            return;
        }
        if held.control || held.alt || held.platform || held.function {
            return;
        }
        // Typing anywhere in the tab looks for a column.
        if let Some(text) = keys.key_char.as_deref().filter(|t| !t.is_empty() && t.chars().all(|c| c.is_alphanumeric() || c == '_')) {
            cx.stop_propagation();
            self.open_find(window, cx);
            // The field's text is selected: what is typed takes its place.
            let typed = text.to_string();
            self.search.update(cx, |search, cx| search.replace(typed, window, cx));
            self.found = 0;
            return;
        }
        if !self.as_list {
            return;
        }
        let rows: Vec<SharedString> = self.relations.out.iter().chain(&self.relations.into).map(Related::id).collect();
        let last = rows.len().checked_sub(1);
        match (keys.key.as_str(), last) {
            ("down", Some(last)) => self.picked = Some(self.picked.map_or(0, |at| (at + 1).min(last))),
            ("up", Some(_)) => self.picked = Some(self.picked.map_or(0, |at| at.saturating_sub(1))),
            ("enter", _) => {
                if let Some(table) = self.picked.and_then(|at| rows.get(at)) {
                    self.open(table, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
}
