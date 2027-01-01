//! Table details (⌘I, docs/PHASE38.md): the panel about one table or view:
//! which one it shows, what has been read of it, and the panel's frame.
//!
//! The shell tells it what the tabs stand on ([`Inspector::sync`]); a chosen
//! table stays until the shell drops the choice. It emits [`Intent`]s for
//! what only the shell can do. Details load on the connection's metadata side
//! ([`jnana_db::Connection::table_details_part`]), so they arrive while a
//! statement runs, and only what the place on show needs is read. What is
//! read is kept ([`Entry`]) and shown again without asking the server, until
//! it is older than [`PART_KEPT_FOR`], Refresh is clicked, or the
//! connection's schema is reloaded.
//!
//! Children:
//! - `head`: the head, the line that says why this table, and the foot
//! - `chooser`: the list of tables under the head
//! - `columns`: the columns, Frequently used, and the chosen one at the foot
//! - `keys`: where keys lead, what points here, indexes and checks
//! - `ddl`: the definition
//!
//! Not here: keeping a choice per connection, ⌘I and ⌘⇧I (`jnana`), the
//! parts' look (`jnana_ui::system`).

mod chooser;
mod columns;
mod ddl;
mod head;
mod keys;

use std::collections::HashMap;
use std::time::{Duration, Instant};
use std::sync::Arc;

use gpui_kit::component::{
    ActiveTheme as _, v_flex,
    input::{EditorState, InputEvent, InputState},
};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Global, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Task, TestSupportExt as _, WeakEntity, Window, WindowId, div, prelude::FluentBuilder as _,
};
use jnana_connections::{CatalogEvent, ConnStatus, ConnectionRegistry, ForeignKeys, ProfileEvent, ProfileStore, RegistryEvent, SchemaCatalog, SchemaSnapshot};
use jnana_db::{DetailsPart, MetaError, MetaRequest, MetaSlot, ObjectKind, PartialDetails, TableDetails};
use jnana_ui::{AppIcon, PanelFilter};
use jnana_ui::actions::{DETAILS_PANEL_CONTEXT, FocusPanelFilter};
use jnana_ui::intent::Intent;
use jnana_ui::system::{EmptyState, ErrorNote, LoadingRow, SheetTab, SheetTabs};
use uuid::Uuid;

/// The object the inspector shows: connection, schema, name.
pub type InspectedObject = (Uuid, SharedString, SharedString);

/// A table or view by name, within one connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableName {
    pub schema: SharedString,
    pub name: SharedString,
}

/// What the tabs of the connection in front stand on, as the shell tells it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetailsContext {
    pub connection: Uuid,
    /// The table the user chose here; it is shown whatever tab is in front.
    pub chosen: Option<TableName>,
    /// The table of the tab in front, else of the last table tab used, else
    /// the tree's selection.
    pub followed: Option<TableName>,
    /// The table of the tab in front.
    pub front_table: Option<TableName>,
    /// The tables open in tabs.
    pub open: Vec<TableName>,
}

/// How long "Copied" stays before the button comes back.
const COPIED_FOR: Duration = Duration::from_secs(2);

/// How long a part read from the server is shown without reading it again.
const PART_KEPT_FOR: Duration = Duration::from_secs(5 * 60);

/// How many tables' details are kept; the least recently shown go first.
const TABLES_KEPT: usize = 32;

/// What the inspector has read of one object. Each part is read when a place
/// that shows it is first opened, then kept.
struct Entry {
    details: Arc<TableDetails>,
    /// The part has been read (perhaps a while ago): it is shown.
    have: [bool; 4],
    /// When the part was last read; `None` reads it again when it is next
    /// shown (after Refresh, or a DDL that could not be read).
    read_at: [Option<Instant>; 4],
    /// Reads under way. They go on when another table is shown (the server
    /// runs the queries anyway), and what they bring is kept for theirs.
    loading: [Option<Task<()>>; 4],
    failed: [Option<SharedString>; 4],
    /// Last shown, to drop the least recently shown past [`TABLES_KEPT`].
    used: Instant,
}

impl Entry {
    fn new(details: TableDetails, now: Instant) -> Self {
        Entry {
            details: Arc::new(details),
            have: [false; 4],
            read_at: [None; 4],
            loading: Default::default(),
            failed: Default::default(),
            used: now,
        }
    }

    fn fresh(&self, part: DetailsPart, now: Instant) -> bool {
        self.read_at[part.index()].is_some_and(|at| now.saturating_duration_since(at) < PART_KEPT_FOR)
    }

    /// Whether showing `part` now must read it: never read, too old or
    /// refreshed, and no read under way.
    fn needs_read(&self, part: DetailsPart, now: Instant) -> bool {
        !self.fresh(part, now) && self.loading[part.index()].is_none()
    }

    /// Puts what was read into the details. A DDL that could not be read is
    /// shown (the server's message) but not counted as read.
    fn store(&mut self, read: &PartialDetails, now: Instant) {
        let details = Arc::make_mut(&mut self.details);
        for &part in &read.parts {
            details.take_part(part, &read.details);
            let ix = part.index();
            self.have[ix] = true;
            self.failed[ix] = None;
            self.read_at[ix] = (part != DetailsPart::Ddl || read.details.ddl.is_ok()).then_some(now);
        }
    }

    /// Refresh: every part is read again when it is next shown; what was read
    /// stays shown meanwhile.
    fn refresh(&mut self) {
        self.read_at = [None; 4];
        self.failed = Default::default();
    }
}

/// Drops the least recently shown entries past [`TABLES_KEPT`], never `keep`.
fn evict(entries: &mut HashMap<InspectedObject, Entry>, keep: &InspectedObject) {
    while entries.len() > TABLES_KEPT {
        let Some(oldest) =
            entries.iter().filter(|(k, _)| *k != keep).min_by_key(|(_, e)| e.used).map(|(k, _)| k.clone())
        else {
            break;
        };
        entries.remove(&oldest);
    }
}

/// The inspector of each window, for its explorer.
#[derive(Default)]
struct Inspectors(HashMap<WindowId, WeakEntity<Inspector>>);

impl Global for Inspectors {}

/// Makes the inspector of `window` (if the shell made one) follow the tree's
/// selection.
pub(crate) fn follow(window: WindowId, object: InspectedObject, cx: &mut App) {
    let Some(inspector) = cx.try_global::<Inspectors>().and_then(|i| i.0.get(&window)).and_then(WeakEntity::upgrade)
    else {
        return;
    };
    inspector.update(cx, |inspector, cx| inspector.follow(object, cx));
}

/// The places of the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Columns,
    Keys,
    Ddl,
}

impl Place {
    /// What showing it reads. Where the columns' keys lead comes with the
    /// constraints.
    fn parts(self) -> &'static [DetailsPart] {
        match self {
            Self::Columns => &[DetailsPart::Columns, DetailsPart::Constraints],
            Self::Keys => &[DetailsPart::Indexes, DetailsPart::Constraints],
            Self::Ddl => &[DetailsPart::Ddl],
        }
    }

    /// Those without which the place has nothing to show.
    fn needs(self) -> &'static [DetailsPart] {
        match self {
            Self::Columns => &[DetailsPart::Columns],
            Self::Keys => &[DetailsPart::Indexes, DetailsPart::Constraints],
            Self::Ddl => &[DetailsPart::Ddl],
        }
    }

    fn noun(self) -> &'static str {
        match self {
            Self::Columns => "columns",
            Self::Keys => "keys",
            Self::Ddl => "DDL",
        }
    }
}

pub struct Inspector {
    connections: Entity<ConnectionRegistry>,
    /// The connection in front, also while it has no table to show.
    connection: Option<Uuid>,
    object: Option<InspectedObject>,
    /// `object` was chosen here and stays.
    chosen: bool,
    /// From the cached schema until the details arrive.
    kind: ObjectKind,
    place: Place,
    /// What has been read, per object (the shown one included).
    entries: HashMap<InspectedObject, Entry>,
    /// Why the shown object's details cannot be read ("Not connected").
    blocked: Option<SharedString>,
    ddl: Entity<EditorState>,
    /// The DDL text in the editor, to set it only when it changes.
    ddl_in_editor: Option<String>,
    /// What is shown changed: read what it needs when next rendered, so a
    /// hidden pane sends nothing to the server.
    stale: bool,
    /// Another table took the panel: its filter and chosen column go.
    moved: bool,
    front_table: Option<TableName>,
    open_tables: Vec<TableName>,
    /// The tab in front has an editor to insert a column name into.
    can_insert: bool,
    columns: columns::Columns,
    chooser: chooser::Chooser,
    /// Where the keyboard was before it came into the panel.
    return_to: Option<FocusHandle>,
    /// The panel's own hold on the keyboard: its ⌘F answers there.
    focus: FocusHandle,
    /// Per connection, the schema snapshot the inspector last saw.
    schemas_seen: HashMap<Uuid, Option<Arc<SchemaSnapshot>>>,
    /// Latest-wins slots on the metadata lane, one for each part.
    slots: [MetaSlot; 4],
    #[cfg(any(test, feature = "test-support"))]
    renders: usize,
    _history: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Intent> for Inspector {}

impl Inspector {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let connections = ConnectionRegistry::global(cx);
        let ddl = cx.new(|cx| EditorState::new(window, cx).language("sql").line_number(false).soft_wrap(true));
        let find = cx.new(|cx| InputState::new(window, cx).placeholder("Find a column"));
        let choose = cx.new(|cx| InputState::new(window, cx).placeholder("Find a table or view"));
        let keys = ForeignKeys::global(cx);
        let focus = cx.focus_handle();
        let filter = cx.new(|cx| PanelFilter::new(find.clone(), window, cx));
        filter.update(cx, |f, _| f.return_focus_to(focus.clone()));
        let subscriptions = vec![
            cx.observe(&filter, |_, _, cx| cx.notify()),
            cx.subscribe(&connections, Self::on_connections_event),
            cx.subscribe(&SchemaCatalog::global(cx), |this, _, event: &CatalogEvent, cx| {
                let CatalogEvent::Changed { connection, .. } = *event;
                this.on_schema_changed(connection, cx);
            }),
            cx.subscribe(&ProfileStore::global(cx), |this, profiles, _: &ProfileEvent, cx| {
                cx.notify();
                let Some((id, _, _)) = this.object.clone() else { return };
                if profiles.read(cx).profile(id).is_none() {
                    this.object = None;
                    this.forget_connection(id, cx);
                }
            }),
            cx.observe(&keys, |_, _, cx| cx.notify()),
            // A column pinned here or in another window.
            crate::favorites::on_change(cx, |this: &mut Self, cx| {
                this.relist(cx);
                this.load_often(cx);
                cx.notify();
            }),
            cx.subscribe(&find, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.relist(cx);
                }
            }),
            cx.subscribe(&choose, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.typed_in_chooser(cx);
                }
            }),
        ];
        // A use recorded, or a run that names the table: counted again when
        // the pane is next drawn, so a hidden one reads nothing.
        let history = jnana_connections::StatementLog::try_global(cx).and_then(|log| log.read(cx).history()).map(|history| {
            let mut changes = history.changes();
            cx.spawn(async move |this, cx| {
                while changes.changed().await.is_ok() {
                    if this.update(cx, |this, cx| this.uses_changed(cx)).is_err() {
                        break;
                    }
                }
            })
        });
        Self {
            connections,
            connection: None,
            object: None,
            chosen: false,
            kind: ObjectKind::Table,
            place: Place::Columns,
            entries: HashMap::new(),
            blocked: None,
            ddl,
            ddl_in_editor: None,
            stale: false,
            moved: false,
            front_table: None,
            open_tables: Vec::new(),
            can_insert: true,
            columns: columns::Columns::new(find, filter),
            focus,
            chooser: chooser::Chooser::new(choose),
            return_to: None,
            schemas_seen: HashMap::new(),
            slots: [MetaSlot::new(), MetaSlot::new(), MetaSlot::new(), MetaSlot::new()],
            #[cfg(any(test, feature = "test-support"))]
            renders: 0,
            _history: history,
            _subscriptions: subscriptions,
        }
        .registered(window, cx)
    }

    /// Lets the explorer of the same window find this inspector, so it can
    /// follow the tree's selection.
    fn registered(self, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let weak = cx.weak_entity();
        let id = window.window_handle().window_id();
        cx.default_global::<Inspectors>().0.insert(id, weak);
        self
    }

    /// Follows the tree's selection, unless a table was chosen here.
    pub(crate) fn follow(&mut self, object: InspectedObject, cx: &mut Context<Self>) {
        if self.chosen || self.object.as_ref() == Some(&object) {
            return;
        }
        self.connection = Some(object.0);
        self.take(Some(object), cx);
    }

    /// What the tabs stand on: the chosen table is shown, else the followed
    /// one. `None`: no connection is in front.
    pub fn sync(&mut self, context: Option<DetailsContext>, cx: &mut Context<Self>) {
        let Some(context) = context else {
            (self.connection, self.front_table, self.chosen) = (None, None, false);
            self.open_tables.clear();
            self.blocked = None;
            self.take(None, cx);
            return cx.notify();
        };
        let id = context.connection;
        let chosen = context.chosen.is_some();
        let object = context.chosen.or(context.followed).map(|table| (id, table.schema, table.name));
        let same = self.connection == Some(id)
            && self.object == object
            && self.chosen == chosen
            && self.front_table == context.front_table
            && self.open_tables == context.open;
        if same {
            return;
        }
        (self.connection, self.chosen) = (Some(id), chosen);
        self.front_table = context.front_table;
        self.open_tables = context.open;
        self.take(object, cx);
        self.relist_choices(cx);
        cx.notify();
    }

    /// Another table (or none) takes the panel.
    fn take(&mut self, object: Option<InspectedObject>, cx: &mut Context<Self>) {
        if self.object == object {
            return;
        }
        self.object = object;
        self.stale = true;
        self.moved = true;
        self.columns.forget();
        self.relist(cx);
        cx.notify();
    }

    /// Shows `schema.name` of `connection`, reading what the place on show
    /// needs unless it is kept.
    pub fn show(&mut self, connection: Uuid, schema: SharedString, name: SharedString, cx: &mut Context<Self>) {
        self.connection = Some(connection);
        self.take(Some((connection, schema, name)), cx);
        self.ensure(cx);
    }

    pub fn object(&self) -> Option<&InspectedObject> {
        self.object.as_ref()
    }

    /// Whether what is shown was chosen here and stays.
    pub fn kept(&self) -> bool {
        self.chosen
    }

    /// Whether the tab in front has an editor to insert into: `false` for a
    /// table tab, where double-clicking a column opens Edit schema and Insert
    /// at cursor is not offered.
    pub fn set_can_insert(&mut self, can_insert: bool, cx: &mut Context<Self>) {
        if self.can_insert != can_insert {
            self.can_insert = can_insert;
            cx.notify();
        }
    }

    /// See [`Inspector::set_can_insert`].
    pub fn can_insert(&self) -> bool {
        self.can_insert
    }

    /// What the inspector shows, for the automation driver: the place open
    /// ("columns", "keys" or "DDL"), the details read so far with the parts
    /// read, and why they can't be read.
    pub fn shown(&self) -> (&'static str, Option<(Arc<TableDetails>, Vec<DetailsPart>)>, Option<&SharedString>) {
        let details = self.details().map(|d| (d.clone(), DetailsPart::ALL.into_iter().filter(|p| self.has(*p)).collect()));
        (self.place_shown().noun(), details, self.blocked.as_ref())
    }

    /// The place on show: the chosen one, which stays when another table
    /// comes; a view, having no keys, shows its columns meanwhile.
    fn place_shown(&self) -> Place {
        match self.place {
            Place::Keys if self.kind == ObjectKind::View => Place::Columns,
            place => place,
        }
    }

    fn on_connections_event(&mut self, _: Entity<ConnectionRegistry>, event: &RegistryEvent, cx: &mut Context<Self>) {
        let Some((id, _, _)) = self.object.clone() else { return };
        match event {
            RegistryEvent::StatusChanged(changed) if *changed == id => {
                match self.connections.read(cx).status(id) {
                    ConnStatus::Connected if self.blocked.is_some() => {
                        self.stale = true;
                        cx.notify();
                    }
                    ConnStatus::Connected | ConnStatus::Connecting => cx.notify(),
                    // The table stays, its details come back with the
                    // connection.
                    _ => {
                        self.blocked = Some("Not connected".into());
                        self.stale = false;
                        cx.notify();
                    }
                }
            }
            _ => {}
        }
    }

    /// The catalog of connection `id` changed. A snapshot replacing another
    /// means DDL ran or the explorer's Refresh was clicked: the details kept
    /// for `id` go, and what is shown is read again. The first snapshot
    /// changes nothing the details were read from, unless the object turns
    /// out to be of another kind than assumed.
    fn on_schema_changed(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let Some(snapshot) = SchemaCatalog::global(cx).read(cx).snapshot(id) else {
            // Disconnected: start afresh when it is back.
            self.schemas_seen.remove(&id);
            self.forget_connection(id, cx);
            return;
        };
        let replaced = matches!(
            self.schemas_seen.insert(id, Some(snapshot.clone())),
            Some(Some(seen)) if !Arc::ptr_eq(&seen, &snapshot)
        );
        if replaced {
            self.forget_connection(id, cx);
        }
        if self.connection == Some(id) {
            self.relist_choices(cx);
        }
        let Some(object) = self.object.clone().filter(|o| o.0 == id) else { return };
        let kind_differs = snapshot.find(&object.1, &object.2).is_some_and(|o| o.kind != self.kind);
        if kind_differs {
            // Read under the wrong kind (DDL of a TABLE for a view): start over.
            self.entries.remove(&object);
        }
        if replaced || kind_differs {
            self.stale = true;
        }
        cx.notify();
    }

    /// The chosen table is no longer in the tables listed.
    fn gone(&self, cx: &App) -> bool {
        let Some((id, schema, name)) = self.object.as_ref().filter(|_| self.chosen) else { return false };
        SchemaCatalog::global(cx).read(cx).snapshot(*id).is_some_and(|tables| tables.find(schema, name).is_none())
    }

    /// Reads what the place on show needs, unless it is kept and fresh or
    /// already being read. Called when the table or the place changes (and on
    /// Refresh), never on every render.
    fn ensure(&mut self, cx: &mut Context<Self>) {
        self.stale = false;
        let Some(object) = self.object.clone() else { return };
        let (id, schema, name) = object.clone();
        let snapshot = SchemaCatalog::global(cx).read(cx).snapshot(id);
        let connections = self.connections.read(cx);
        let Some(conn) = connections.metadata(id) else {
            self.blocked = Some("Not connected".into());
            cx.notify();
            return;
        };
        self.blocked = None;
        let kind = snapshot.as_ref().and_then(|s| s.find(&schema, &name).map(|o| o.kind)).unwrap_or(ObjectKind::Table);
        // Only the first time: the snapshot events keep it current after.
        self.schemas_seen.entry(id).or_insert(snapshot);
        let now = Instant::now();
        let slots = self.slots;
        let entry = self
            .entries
            .entry(object.clone())
            .or_insert_with(|| Entry::new(TableDetails::empty(&schema, &name, kind), now));
        entry.used = now;
        self.kind = entry.details.kind;
        let shown = self.place_shown();
        let Some(entry) = self.entries.get_mut(&object) else { return };
        // One read at a time, so that clicking through tables leaves one
        // waiting, not one per part. On PostgreSQL and MySQL it brings every
        // part; on Oracle the next is asked for when it is back.
        let parts = shown.parts();
        let reading = parts.iter().any(|part| entry.loading[part.index()].is_some());
        let keyless = |part: DetailsPart| self.kind == ObjectKind::View && part == DetailsPart::Constraints;
        if !reading && let Some(&part) = parts.iter().find(|part| !keyless(**part) && entry.needs_read(**part, now)) {
            let ticket = conn.table_details_part(&schema, &name, entry.details.kind, part, MetaRequest::now(Some(slots[part.index()])));
            let key = object.clone();
            entry.failed[part.index()] = None;
            entry.loading[part.index()] = Some(cx.spawn(async move |this, cx| {
                let result = ticket.await;
                _ = this.update(cx, |this, cx| this.part_read(&key, part, result, cx));
            }));
        }
        evict(&mut self.entries, &object);
        self.relist(cx);
        if shown == Place::Keys {
            ForeignKeys::global(cx).update(cx, |keys, cx| keys.want_all(id, cx));
        }
        cx.notify();
    }

    /// A read of `part` of `object` ended: what it brought is kept for that
    /// object, whichever is shown now. An object forgotten meanwhile drops
    /// the late answer.
    fn part_read(&mut self, object: &InspectedObject, part: DetailsPart, result: Result<Arc<PartialDetails>, MetaError>, cx: &mut Context<Self>) {
        let parts = self.place_shown().parts();
        if let Some(entry) = self.entries.get_mut(object) {
            entry.loading[part.index()] = None;
            match result {
                Ok(read) => {
                    let now = Instant::now();
                    entry.store(&read, now);
                    // The place's next part, once this one is drawn.
                    let rest = parts.iter().any(|p| *p != part && entry.needs_read(*p, now));
                    self.stale |= rest && self.object.as_ref() == Some(object);
                }
                // Replaced by a later read in the slot: left unread, asked
                // again on the next render.
                Err(MetaError::Superseded) => self.stale = true,
                Err(e) => entry.failed[part.index()] = Some(e.to_string().into()),
            }
        }
        if self.object.as_ref() == Some(object) {
            self.relist(cx);
            if part == DetailsPart::Columns {
                self.load_often(cx);
            }
        }
        cx.notify();
    }

    /// Refresh (head), and Try again: reads what is on show again now, the
    /// rest when it is next shown.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if let Some(entry) = self.object.as_ref().and_then(|o| self.entries.get_mut(o)) {
            entry.refresh();
        }
        self.ensure(cx);
        self.load_often(cx);
    }

    /// Drops what was read (or is being read) on connection `id`.
    fn forget_connection(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.entries.retain(|(conn, _, _), _| *conn != id);
        self.relist(cx);
        cx.notify();
    }

    fn entry(&self) -> Option<&Entry> {
        self.object.as_ref().and_then(|o| self.entries.get(o))
    }

    /// The shown object's details as read so far; parts not read are empty.
    fn details(&self) -> Option<&Arc<TableDetails>> {
        self.entry().map(|e| &e.details)
    }

    fn has(&self, part: DetailsPart) -> bool {
        self.entry().is_some_and(|e| e.have[part.index()])
    }

    fn reading(&self) -> bool {
        self.entry().is_some_and(|e| self.place_shown().parts().iter().any(|part| e.loading[part.index()].is_some()))
    }

    /// The keyboard goes back where it was before the panel had it.
    fn give_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.return_to.take() {
            Some(focus) => focus.focus(window, cx),
            None => window.blur(cx),
        }
    }

    fn render_places(&self, cx: &mut Context<Self>) -> AnyElement {
        // A plain view has neither keys nor indexes.
        let places: Vec<Place> = [Some(Place::Columns), (self.kind != ObjectKind::View).then_some(Place::Keys), Some(Place::Ddl)].into_iter().flatten().collect();
        let shown = self.place_shown();
        let selected = places.iter().position(|place| *place == shown).unwrap_or(0);
        let keys = self.key_count(cx);
        let order = places.clone();
        let choose = cx.listener(move |this, ix: &usize, window, cx| {
            if let Some(place) = order.get(*ix).filter(|place| **place != this.place_shown()) {
                this.place = *place;
                // Another place has nothing of the filter.
                this.columns.filter.update(cx, |f, cx| f.clear(window, cx));
                // Read what it needs when next rendered, unless kept.
                this.stale = true;
            }
            cx.notify();
        });
        let tabs = places
            .into_iter()
            .fold(SheetTabs::new("inspector-places", selected, move |n, window, cx| choose(&n, window, cx)).in_panel(), |tabs, place| {
                tabs.tab(match place {
                    Place::Columns => SheetTab::place("Columns"),
                    Place::Keys => SheetTab::place("Keys & indexes").short("Keys").count(keys),
                    Place::Ddl => SheetTab::place("DDL"),
                })
            });
        // Only the columns have something to filter.
        match self.filterable() {
            true => tabs.filter("columns", &self.columns.filter),
            false => tabs,
        }
        .into_any_element()
    }

    /// The columns are on show.
    fn filterable(&self) -> bool {
        self.place_shown() == Place::Columns && self.has(DetailsPart::Columns)
    }

    /// What stands in the content's place while there is none.
    fn message(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Some((id, _, name)) = self.object.clone() else {
            let empty = EmptyState::new("inspector-nothing", AppIcon::Table, "No table yet").description("Open a table, or choose one here.");
            let choose = cx.listener(|this, _, window, cx| this.open_chooser(window, cx));
            return Some(match self.connection {
                Some(_) => empty.action("inspector-nothing-choose", "Choose a table", choose).into_any_element(),
                None => empty.into_any_element(),
            });
        };
        if self.gone(cx) {
            let follow = cx.listener(move |_, _, _, cx| cx.emit(Intent::FollowTabs { connection: id }));
            return Some(
                EmptyState::new("inspector-gone", AppIcon::Table, format!("{name} is no longer there"))
                    .description("It was dropped or renamed.")
                    .action("inspector-gone-follow", "Follow tabs", follow)
                    .into_any_element(),
            );
        }
        if self.blocked.is_some() {
            if matches!(self.connections.read(cx).status(id), ConnStatus::Connecting) {
                return Some(LoadingRow::new("Connecting…").id("inspector-loading").into_any_element());
            }
            let connect = cx.listener(move |_, _, _, cx| cx.emit(Intent::OpenConnection(id)));
            return Some(
                EmptyState::new("inspector-offline", AppIcon::Connections, "Not connected")
                    .description("The details are read from the server.")
                    .action("inspector-connect", "Connect", connect)
                    .into_any_element(),
            );
        }
        let shown = self.place_shown();
        let noun = shown.noun();
        let failed = self.entry().and_then(|entry| shown.needs().iter().find_map(|part| entry.failed[part.index()].clone()));
        if let Some(why) = failed {
            let copied = why.to_string();
            let note = ErrorNote::new("inspector-failed", format!("Couldn’t read the {noun} of {name}"))
                .body(why)
                .fix("Try again", cx.listener(|this, _, _, cx| this.refresh(cx)))
                .quiet_action("Copy error", move |_, _, cx| cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(copied.clone())));
            return Some(div().p_3().child(note).into_any_element());
        }
        // The definition says itself that it is on its way.
        if shown == Place::Ddl || shown.needs().iter().all(|part| self.has(*part)) {
            return None;
        }
        Some(LoadingRow::new(format!("Reading the {noun}…")).id("inspector-loading").into_any_element())
    }
}

/// Test support (feature `test-support`): details as if they had loaded,
/// for the headless UI suite, which has no database.
#[cfg(any(test, feature = "test-support"))]
impl Inspector {
    pub fn show_loaded(&mut self, connection: Uuid, details: TableDetails, cx: &mut Context<Self>) {
        let object: InspectedObject = (connection, details.schema.clone().into(), details.name.clone().into());
        self.connection = Some(connection);
        self.take(Some(object.clone()), cx);
        self.kind = details.kind;
        self.stale = false;
        self.blocked = None;
        let now = Instant::now();
        let mut entry = Entry::new(details.clone(), now);
        entry.store(&PartialDetails { details, parts: DetailsPart::ALL.to_vec() }, now);
        self.entries.insert(object, entry);
        self.relist(cx);
        self.load_often(cx);
        cx.notify();
    }

    /// Whether the shown object's `part` has been read.
    pub fn has_read(&self, part: DetailsPart) -> bool {
        self.has(part)
    }

    /// How often the pane has been drawn.
    pub fn renders(&self) -> usize {
        self.renders
    }
}

impl Render for Inspector {
    /// The window keeps this pane's last drawing until the pane notifies
    /// (`cached`): what is read here must be its own state, or be watched.
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(any(test, feature = "test-support"))]
        {
            self.renders += 1;
        }
        if self.moved {
            self.moved = false;
            self.columns.filter.update(cx, |f, cx| f.clear(window, cx));
        }
        if self.stale {
            self.ensure(cx);
        }
        self.recount(cx);
        self.name_filter(window, cx);
        if self.place_shown() == Place::Ddl {
            self.fill_ddl(window, cx);
        }
        let message = self.message(cx);
        let content = match (self.details().cloned(), self.place_shown()) {
            _ if message.is_some() => None,
            (Some(d), Place::Columns) => Some(self.render_columns(&d, cx)),
            (Some(d), Place::Keys) => Some(self.render_keys(&d, cx)),
            (Some(d), Place::Ddl) => Some(self.render_ddl(&d, cx)),
            (None, _) => None,
        };
        let head = self.render_head(cx);
        let why = self.render_why(cx);
        let tabs = (self.object.is_some() && !self.gone(cx)).then(|| self.render_places(cx));
        let has_content = content.is_some();
        // The tabs (the filter's field is in their row) over what is on show.
        let body = v_flex().flex_1().min_h_0().w_full().children(tabs).child(v_flex().flex_1().min_h_0().w_full().children(message).children(content));
        let body = self.walked(body, cx);
        let foot = has_content.then(|| self.render_foot(cx)).flatten();
        let list = self.chooser.open.then(|| self.render_chooser(cx));
        let theme = cx.theme();
        let (bg, fg) = (theme.sidebar, theme.sidebar_foreground);
        let panel = v_flex()
            .id("inspector")
            .relative()
            .size_full()
            .min_w_0()
            .bg(bg)
            .text_color(fg)
            // Before the panel takes the keyboard, where it was.
            .capture_any_mouse_down(cx.listener(|this, _, window, cx| this.remember_focus(window, cx)))
            .key_context(DETAILS_PANEL_CONTEXT)
            .track_focus(&self.focus)
            // ⌘F with the keyboard in the panel.
            .on_action(cx.listener(|this, _: &FocusPanelFilter, window, cx| match this.filterable() {
                true => this.columns.filter.update(cx, |f, cx| f.show(window, cx)),
                false => cx.propagate(),
            }))
            .child(head)
            .children(why)
            .child(body)
            .children(foot);
        // Found by tests as `inspector`, in every state it is drawn in.
        panel.when_some(list, |panel, list| self.with_chooser(panel, list, cx)).test_support()
    }
}

impl Inspector {
    fn remember_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typing = [&self.columns.find, &self.chooser.field]
            .into_iter()
            .any(|field| gpui_kit::Focusable::focus_handle(field.read(cx), cx).is_focused(window));
        if !typing && !self.focus.is_focused(window) && let Some(focus) = window.focused(cx) {
            self.return_to = Some(focus);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(part: DetailsPart, ddl: Result<String, String>) -> PartialDetails {
        let mut details = TableDetails::empty("S", "T", ObjectKind::Table);
        details.row_estimate = Some(7);
        details.ddl = ddl;
        PartialDetails { details, parts: vec![part] }
    }

    fn object(conn: Uuid, name: &str) -> InspectedObject {
        (conn, "S".into(), SharedString::from(name.to_string()))
    }

    #[test]
    fn a_part_is_read_once_then_kept_until_it_is_too_old() {
        let t0 = Instant::now();
        let mut entry = Entry::new(TableDetails::empty("S", "T", ObjectKind::Table), t0);
        assert!(DetailsPart::ALL.iter().all(|p| entry.needs_read(*p, t0)), "nothing read yet");
        entry.store(&read(DetailsPart::Columns, Ok(String::new())), t0);
        assert!(entry.have[0] && entry.details.row_estimate == Some(7));
        assert!(!entry.needs_read(DetailsPart::Columns, t0 + Duration::from_secs(60)), "kept");
        assert!(entry.needs_read(DetailsPart::Indexes, t0), "only the part read is kept");
        let late = t0 + PART_KEPT_FOR;
        assert!(entry.needs_read(DetailsPart::Columns, late), "too old: read again");
        assert!(entry.have[0], "and shown meanwhile");
    }

    #[test]
    fn refresh_reads_every_part_again_and_a_failed_ddl_is_retried() {
        let t0 = Instant::now();
        let mut entry = Entry::new(TableDetails::empty("S", "T", ObjectKind::Table), t0);
        entry.store(&read(DetailsPart::Columns, Ok(String::new())), t0);
        entry.store(&read(DetailsPart::Ddl, Err("ORA-31603".into())), t0);
        assert!(entry.have[3] && entry.details.ddl.is_err(), "the server's message is shown");
        assert!(entry.needs_read(DetailsPart::Ddl, t0), "but read again next time");
        entry.refresh();
        assert!(entry.needs_read(DetailsPart::Columns, t0) && entry.have[0], "refreshed, still shown");
    }

    #[test]
    fn engines_that_read_everything_fill_every_part() {
        let t0 = Instant::now();
        let mut entry = Entry::new(TableDetails::empty("S", "T", ObjectKind::Table), t0);
        let all = PartialDetails { parts: DetailsPart::ALL.to_vec(), ..read(DetailsPart::Columns, Ok("CREATE".into())) };
        entry.store(&all, t0);
        assert!(DetailsPart::ALL.iter().all(|p| !entry.needs_read(*p, t0)));
    }

    #[test]
    fn the_least_recently_shown_go_first_never_the_shown_one() {
        let (conn, t0) = (Uuid::new_v4(), Instant::now());
        let mut entries = HashMap::new();
        for i in 0..=TABLES_KEPT {
            let at = t0 + Duration::from_millis(i as u64);
            entries.insert(object(conn, &format!("T{i}")), Entry::new(TableDetails::empty("S", "T", ObjectKind::Table), at));
        }
        evict(&mut entries, &object(conn, "T0"));
        assert_eq!(entries.len(), TABLES_KEPT);
        assert!(entries.contains_key(&object(conn, "T0")), "the shown one stays");
        assert!(!entries.contains_key(&object(conn, "T1")), "the oldest other one went");
    }
}
