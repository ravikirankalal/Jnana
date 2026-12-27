//! The inspector pane: details of one table or view (Columns, Indexes,
//! Constraints, DDL), at the right edge of the query tab area (⌘I).
//!
//! The shell mounts it under the query tab bar and calls [`Inspector::show`]
//! for the table of the table tab in front (or, with a regular tab in front,
//! of the last table tab used, naming it with [`Inspector::set_from_tab`]);
//! it emits [`Intent`]s for what only the shell can do (open a query
//! tab, hide the pane, go to a tab, insert into the editor). Details load on the
//! connection's metadata side ([`jnana_db::Connection::table_details_part`]),
//! so they arrive while a statement runs, and only the part the open tab
//! shows is read: a table opens with its columns alone. What is read is kept
//! ([`Entry`]) and shown again without asking the server, until it is older
//! than [`PART_KEPT_FOR`] when its tab is opened, Refresh is clicked, or the
//! connection's schema is reloaded (DDL ran, or the explorer's Refresh).

use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::base::TestSupportExt as _;

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, h_flex, v_flex,
    button::{Button, ButtonVariants as _},
    menu::{ContextMenuExt as _, PopupMenuItem},
    input::{Editor, EditorState},
    tab::{Tab, TabBar},
};
use std::collections::HashMap;

use gpui_kit::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, ElementId, Entity, EventEmitter, Global,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Task, WeakEntity, Window, WindowId, div, prelude::FluentBuilder as _, relative, rems,
    uniform_list,
};
use jnana_ui::intent::{Intent, TabTarget};
use jnana_connections::{CatalogEvent, ConnStatus, ConnectionRegistry, ProfileEvent, ProfileStore, RegistryEvent, SchemaCatalog, SchemaSnapshot};
use jnana_db::{DetailsPart, MetaError, MetaRequest, MetaSlot, ObjectKind, PartialDetails, TableDetails, fmt};
use jnana_ui::AppIcon;
use jnana_ui::system::{Band, IconButton, LoadingRow, MetaLine};
use uuid::Uuid;

/// The object the inspector shows: connection, schema, name.
pub type InspectedObject = (Uuid, SharedString, SharedString);


/// How long "Copied N names" stays before the button comes back.
const COPIED_FOR: Duration = Duration::from_secs(2);

/// How long a part read from the server is shown without reading it again:
/// opening its tab later than that reads it again. Refresh in the header,
/// DDL run in Jnana and the explorer's Refresh (a new schema snapshot) read
/// it again sooner.
const PART_KEPT_FOR: Duration = Duration::from_secs(5 * 60);

/// How many tables' details are kept; the least recently shown go first.
const TABLES_KEPT: usize = 32;

/// What the inspector has read of one object. Each part (the data of one
/// tab) is read when its tab is first opened, then kept: going back to the
/// table or the tab shows it without asking the server, until it is older
/// than [`PART_KEPT_FOR`] or Refresh is clicked.
struct Entry {
    details: Arc<TableDetails>,
    /// The part has been read (perhaps a while ago): it is shown.
    have: [bool; 4],
    /// When the part was last read; `None` reads it again when its tab is
    /// opened (after Refresh, or a DDL that could not be read).
    read_at: [Option<Instant>; 4],
    /// Reads under way. They go on when another table is shown (the server
    /// runs the queries anyway), and what they bring is kept.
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

    /// Whether opening `part`'s tab now must read it: never read, too old or
    /// refreshed, and no read under way.
    fn needs_read(&self, part: DetailsPart, now: Instant) -> bool {
        !self.fresh(part, now) && self.loading[part.index()].is_none()
    }

    /// Puts what was read into the details. A DDL that could not be read is
    /// shown (the server's message) but not counted as read, so opening the
    /// tab again retries it.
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

    /// Refresh: every part is read again when its tab is opened; what was
    /// read stays shown meanwhile.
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InspectorTab {
    Columns,
    Indexes,
    Constraints,
    Ddl,
}

impl InspectorTab {
    const ALL: [InspectorTab; 4] = [Self::Columns, Self::Indexes, Self::Constraints, Self::Ddl];

    /// The part of the details this tab shows.
    fn part(self) -> DetailsPart {
        match self {
            Self::Columns => DetailsPart::Columns,
            Self::Indexes => DetailsPart::Indexes,
            Self::Constraints => DetailsPart::Constraints,
            Self::Ddl => DetailsPart::Ddl,
        }
    }

    fn noun(self) -> &'static str {
        match self {
            Self::Columns => "columns",
            Self::Indexes => "indexes",
            Self::Constraints => "constraints",
            Self::Ddl => "DDL",
        }
    }
}

pub struct Inspector {
    connections: Entity<ConnectionRegistry>,
    object: Option<InspectedObject>,
    /// From the cached schema until the details arrive.
    kind: ObjectKind,
    tab: InspectorTab,
    /// What has been read, per object (the shown one included).
    entries: HashMap<InspectedObject, Entry>,
    /// Why the shown object's details cannot be read ("Not connected").
    blocked: Option<SharedString>,
    ddl: Entity<EditorState>,
    /// The DDL text in the editor, to set it only when it changes (setting
    /// it needs the window, so it happens in render).
    ddl_in_editor: Option<String>,
    /// The object or tab changed: read what the tab shows (if not kept) when
    /// next rendered, so a hidden pane sends nothing to the server.
    stale: bool,
    /// The table tab the details come from, named while a regular query tab
    /// is in front ("From tab orders, the last table tab you used").
    from_tab: Option<SharedString>,
    /// The tab in front has an editor to insert a column name into (a
    /// regular query tab). Phase 22: a table tab has none, so double-click
    /// does nothing there and Insert at cursor is not offered.
    can_insert: bool,
    /// "Copied 7 names", shown in place of Copy all names for a moment.
    copied_names: Option<(usize, Task<()>)>,
    /// Per connection, the schema snapshot the inspector last saw (`None`:
    /// details were read before the tables were listed). A new snapshot
    /// replacing one means DDL or Refresh; the first one only lists what
    /// was already there.
    schemas_seen: HashMap<Uuid, Option<Arc<SchemaSnapshot>>>,
    /// The inspector's latest-wins slot on the metadata lane: a part asked
    /// for replaces the inspector's queued one, so clicking through tables
    /// leaves at most one read running and one queued.
    slot: MetaSlot,
    #[cfg(any(test, feature = "test-support"))]
    renders: usize,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Intent> for Inspector {}

impl Inspector {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let connections = ConnectionRegistry::global(cx);
        let ddl = cx.new(|cx| EditorState::new(window, cx).language("sql").line_number(false).soft_wrap(true));
        let subscriptions = vec![
            cx.subscribe(&connections, Self::on_connections_event),
            cx.subscribe(&SchemaCatalog::global(cx), |this, _, event: &CatalogEvent, cx| {
                let CatalogEvent::Changed { connection, .. } = *event;
                this.on_schema_changed(connection, cx);
            }),
            cx.subscribe(&ProfileStore::global(cx), |this, profiles, _: &ProfileEvent, cx| {
                // The DDL tab says how the engine's DDL was made.
                cx.notify();
                let Some((id, _, _)) = this.object.clone() else { return };
                if profiles.read(cx).profile(id).is_none() {
                    this.object = None;
                    this.forget_connection(id, cx);
                    cx.notify();
                }
            }),
        ];
        Self {
            connections,
            object: None,
            kind: ObjectKind::Table,
            tab: InspectorTab::Columns,
            entries: HashMap::new(),
            blocked: None,
            ddl,
            ddl_in_editor: None,
            stale: false,
            from_tab: None,
            can_insert: true,
            copied_names: None,
            schemas_seen: HashMap::new(),
            slot: MetaSlot::new(),
            #[cfg(any(test, feature = "test-support"))]
            renders: 0,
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

    /// Follows the tree's selection: shows `object` from the next render on
    /// (the shell renders the pane only while it is open). Called by the
    /// explorer; does not open the pane.
    pub(crate) fn follow(&mut self, object: InspectedObject, cx: &mut Context<Self>) {
        if self.object.as_ref() == Some(&object) {
            return;
        }
        // Another table than the tab's: it is no longer "from tab …".
        self.from_tab = None;
        self.object = Some(object);
        self.stale = true;
        cx.notify();
    }

    /// Shows `schema.name` of `connection`, reading what the open tab shows
    /// unless it is kept. Showing the object already shown keeps what is read.
    pub fn show(&mut self, connection: Uuid, schema: SharedString, name: SharedString, cx: &mut Context<Self>) {
        let object = (connection, schema, name);
        if self.object.as_ref() != Some(&object) {
            self.from_tab = None;
        }
        self.object = Some(object);
        self.ensure(cx);
    }

    /// Shows the table of the query tab in front: `from_tab` names the table
    /// tab it comes from when a regular tab is in front. Reads when next
    /// rendered, so a hidden pane sends nothing to the server.
    pub fn present(&mut self, object: InspectedObject, from_tab: Option<SharedString>, cx: &mut Context<Self>) {
        self.from_tab = from_tab;
        if self.object.as_ref() != Some(&object) {
            self.object = Some(object);
            self.stale = true;
        }
        cx.notify();
    }

    pub fn object(&self) -> Option<&InspectedObject> {
        self.object.as_ref()
    }

    /// Names the table tab the details come from while another (regular)
    /// tab is in front; `None` when the shown table is the front tab's own.
    /// Shows nothing (the connection in front has no table to show).
    pub fn clear(&mut self, cx: &mut Context<Self>) {
        if self.object.is_some() || self.from_tab.is_some() {
            self.object = None;
            self.from_tab = None;
            self.blocked = None;
            cx.notify();
        }
    }

    pub fn set_from_tab(&mut self, tab: Option<SharedString>, cx: &mut Context<Self>) {
        if self.from_tab != tab {
            self.from_tab = tab;
            cx.notify();
        }
    }

    /// Whether the tab in front has an editor to insert into. The shell sets
    /// it whenever the front tab changes: `false` for a table tab (phase 22:
    /// no editor), `true` for a regular query tab. While `false`,
    /// double-clicking a column does nothing and the row's Insert button and
    /// its menu's Insert at cursor are not shown; Copy name stays.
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

    /// The table tab named in the "From tab …" bar, if shown.
    pub fn from_tab(&self) -> Option<&SharedString> {
        self.from_tab.as_ref()
    }

    /// What the inspector shows, for the automation driver: the tab open
    /// ("columns", "indexes", "constraints" or "DDL"), the details read so
    /// far with the parts read, and why they can't be read.
    pub fn shown(&self) -> (&'static str, Option<(Arc<TableDetails>, Vec<DetailsPart>)>, Option<&SharedString>) {
        let details = self.details().map(|d| (d.clone(), DetailsPart::ALL.into_iter().filter(|p| self.has(*p)).collect()));
        (self.tab.noun(), details, self.blocked.as_ref())
    }

    /// The column names of the shown table, in table order.
    fn column_names(&self) -> Vec<String> {
        self.details().map(|d| d.columns.iter().map(|c| c.name.clone()).collect()).unwrap_or_default()
    }

    /// Copy all names: the column names, comma-separated, then says so for a moment.
    fn copy_all_names(&mut self, cx: &mut Context<Self>) {
        let names = self.column_names();
        if names.is_empty() {
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(names.join(", ")));
        let clear = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            _ = this.update(cx, |this, cx| {
                this.copied_names = None;
                cx.notify();
            });
        });
        self.copied_names = Some((names.len(), clear));
        cx.notify();
    }

    /// Insert at cursor: the column name, quoted when the engine needs it.
    /// Nothing while the tab in front has no editor (a table tab).
    fn insert_name(&mut self, name: &str, cx: &mut Context<Self>) {
        if !self.can_insert {
            return;
        }
        let engine = self.object.as_ref().and_then(|o| self.connections.read(cx).profile(o.0).map(|p| p.engine));
        let text = match engine {
            Some(engine) => jnana_db::sql::quote_ident(name, engine),
            None => name.to_string(),
        };
        cx.emit(Intent::InsertText(text));
    }

    /// The shown table's Edit schema tab; `column`: the line to select. None
    /// for a view.
    fn edit_schema(&mut self, column: Option<SharedString>, cx: &mut Context<Self>) {
        if self.kind != ObjectKind::Table {
            return;
        }
        if let Some((connection, schema, name)) = self.object.clone() {
            cx.emit(Intent::EditSchema { connection, schema, name, column });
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
                    ConnStatus::Connected | ConnStatus::Connecting => {}
                    // The table stays (it is the query tab's), its details
                    // come back with the connection.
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

    /// The catalog of connection `id` changed (stored, invalidated or dropped). A
    /// snapshot replacing another means DDL ran or the explorer's Refresh
    /// was clicked: the details kept for `id` go, and the open tab's part
    /// is read again. The first snapshot (the tables listed after
    /// connecting) changes nothing the details were read from, so they stay
    /// unless the object turns out to be of another kind than assumed (a
    /// view taken for a table).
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
        let Some(object) = self.object.clone().filter(|o| o.0 == id) else { return };
        let kind_differs = snapshot.find(&object.1, &object.2).is_some_and(|o| o.kind != self.kind);
        if kind_differs {
            // Read under the wrong kind (DDL of a TABLE for a view): start over.
            self.entries.remove(&object);
        }
        if replaced || kind_differs {
            self.stale = true;
            cx.notify();
        }
    }

    /// Reads the part the open tab shows, unless it is kept and fresh or
    /// already being read. Called when the object or the tab changes (and
    /// on Refresh), never on every render.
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
        let slot = self.slot;
        let entry = self
            .entries
            .entry(object.clone())
            .or_insert_with(|| Entry::new(TableDetails::empty(&schema, &name, kind), now));
        entry.used = now;
        self.kind = entry.details.kind;
        let part = self.tab.part();
        if entry.needs_read(part, now) {
            let kind = entry.details.kind;
            let ticket = conn.table_details_part(&schema, &name, kind, part, MetaRequest::now(Some(slot)));
            let key = object.clone();
            entry.loading[part.index()] = Some(cx.spawn(async move |this, cx| {
                let result = ticket.await;
                _ = this.update(cx, |this, cx| this.part_read(&key, part, result, cx));
            }));
        }
        evict(&mut self.entries, &object);
        cx.notify();
    }

    /// A read of `part` of `object` ended: keeps what it brought, whichever
    /// object is shown now, then reads what is shown now if it waited. An
    /// object forgotten meanwhile (DDL, Refresh of the schema, disconnect)
    /// drops the late answer.
    fn part_read(
        &mut self,
        object: &InspectedObject,
        part: DetailsPart,
        result: Result<Arc<PartialDetails>, MetaError>,
        cx: &mut Context<Self>,
    ) {
        if let Some(entry) = self.entries.get_mut(object) {
            entry.loading[part.index()] = None;
            match result {
                Ok(read) => entry.store(&read, Instant::now()),
                // Replaced by a later read in the slot: left unread, asked
                // again on the next render.
                Err(MetaError::Superseded) => self.stale = true,
                Err(e) => entry.failed[part.index()] = Some(e.to_string().into()),
            }
        }
        cx.notify();
    }

    /// Refresh (header): reads the open tab's part again now, and every
    /// other part when its tab is next opened.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if let Some(entry) = self.object.as_ref().and_then(|o| self.entries.get_mut(o)) {
            entry.refresh();
        }
        self.ensure(cx);
    }

    /// Drops what was read (or is being read) on connection `id`.
    fn forget_connection(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.entries.retain(|(conn, _, _), _| *conn != id);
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

    fn ddl_text(&self) -> Option<String> {
        self.has(DetailsPart::Ddl).then(|| self.details().and_then(|d| d.ddl.clone().ok())).flatten()
    }

    fn copy_ddl(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.ddl_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn open_ddl(&mut self, cx: &mut Context<Self>) {
        if let (Some(text), Some((connection, _, _))) = (self.ddl_text(), self.object.clone()) {
            cx.emit(Intent::OpenSql { connection, sql: text, run: false });
        }
    }

    // ---------------------------------------------------------------------
    // Rendering
    // ---------------------------------------------------------------------

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let (name, meta): (SharedString, Vec<SharedString>) = match &self.object {
            Some((_, schema, name)) => (name.clone(), vec![schema.clone(), self.kind.label().into()]),
            None => ("Details".into(), Vec::new()),
        };
        Band::header("inspector-header")
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .when(self.object.is_some(), |this| {
                        this.child(Icon::new(AppIcon::for_object(self.kind)).small().text_color(muted))
                    })
                    .child(div().flex_none().max_w(relative(0.7)).truncate().text_sm().font_weight(gpui_kit::FontWeight::SEMIBOLD).child(name))
                    .child(MetaLine::new("inspector-header-meta").items(meta).truncate()),
            )
            .child(
                h_flex()
                    .flex_none()
                    // Tables only: a view is a query.
                    .when(self.object.is_some() && self.kind == ObjectKind::Table, |this| {
                        this.child(
                            IconButton::new("inspector-edit-schema", AppIcon::Write, "Edit schema")
                                .on_click(cx.listener(|this, _, _, cx| this.edit_schema(None, cx))),
                        )
                    })
                    .when(self.object.is_some(), |this| {
                        let reading = self.entry().is_some_and(|e| e.loading[self.tab.part().index()].is_some());
                        this.child(
                            IconButton::new("inspector-refresh", AppIcon::Refresh, "Read the details again from the server")
                                .loading(reading)
                                .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
                        )
                    })
                    .child(
                        IconButton::new("inspector-close", AppIcon::Close, "Close details")
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(Intent::HideDetails))),
                    ),
            )
    }

    fn render_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        // Counts only for parts already read: an unread tab has no number yet.
        let details = self.details().cloned();
        let (indexes, constraints) = (self.has(DetailsPart::Indexes), self.has(DetailsPart::Constraints));
        let count = |n: Option<usize>| {
            n.map(|n| div().ml(rems(0.375)).text_xs().text_color(muted).child(n.to_string()))
        };
        let selected = InspectorTab::ALL.iter().position(|t| *t == self.tab).unwrap_or(0);
        let entity = cx.entity().downgrade();
        // Small tabs, as drawn, so all four fit the pane's default width;
        // a narrower pane scrolls the last ones.
        TabBar::new("inspector-tabs")
            .w_full()
            .small()
            .selected_index(selected)
            .child(Tab::new().small().label("Columns"))
            .child(
                Tab::new()
                    .small()
                    .label("Indexes")
                    .children(count(details.as_ref().filter(|_| indexes).map(|d| d.indexes.len()))),
            )
            .child(
                Tab::new()
                    .small()
                    .label("Constraints")
                    .children(count(details.as_ref().filter(|_| constraints).map(|d| d.listed_constraints().count()))),
            )
            .child(Tab::new().small().label("DDL"))
            .on_click(move |ix, _, cx| {
                if let Some(tab) = InspectorTab::ALL.get(*ix).copied() {
                    _ = entity.update(cx, |this, cx| {
                        if this.tab != tab {
                            this.tab = tab;
                            // Read its part when next rendered, unless kept.
                            this.stale = true;
                        }
                        cx.notify();
                    });
                }
            })
    }

    /// A short muted message in the body, in place of the open tab's
    /// content: nothing selected, not connected, reading, or failed. The DDL
    /// tab shows its own reading state.
    fn render_message(&self, cx: &App) -> Option<AnyElement> {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let failed = |title: String, e: SharedString| {
            v_flex()
                .p_3()
                .gap_1()
                .child(
                    h_flex()
                        .gap_1p5()
                        .text_sm()
                        .child(Icon::new(AppIcon::Error).small().text_color(theme.danger))
                        .child(title),
                )
                .child(div().text_xs().text_color(theme.danger).child(e))
                .into_any_element()
        };
        if self.object.is_none() {
            return Some(
                div().p_3().text_sm().text_color(muted).child("Select a table to see its details.").into_any_element(),
            );
        }
        if let Some(e) = &self.blocked {
            return Some(failed("Couldn’t load details".into(), e.clone()));
        }
        let part = self.tab.part();
        if let Some(e) = self.entry().and_then(|entry| entry.failed[part.index()].clone()) {
            return Some(failed(format!("Couldn’t load {}", self.tab.noun()), e));
        }
        if self.has(part) || part == DetailsPart::Ddl {
            return None;
        }
        Some(LoadingRow::new(format!("Loading {}…", self.tab.noun())).id("inspector-loading").into_any_element())
    }

    /// "From tab orders, the last table tab you used" and Go to tab, under
    /// the inspector's tabs while a regular query tab is in front.
    fn render_from_tab(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tab = self.from_tab.clone()?;
        let theme = cx.theme();
        Some(
            Band::sub_header("inspector-from-tab")
                .filled()
                .child(
                    h_flex()
                        .min_w_0()
                        .flex_1()
                        .child(div().flex_none().child("From tab\u{a0}"))
                        .child(div().flex_shrink_0().max_w(relative(0.6)).truncate().text_color(theme.foreground).child(tab))
                        .child(div().min_w_0().truncate().child(", the last table tab you used")),
                )
                .child(
                    Button::new("inspector-go-to-tab")
                        .ghost()
                        .xsmall()
                        .accessibility_label("Go to tab")
                        .child(div().text_color(theme.primary).child("Go to tab"))
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(Intent::GoToTab(TabTarget::LastTableTab)))),
                )
                .into_any_element(),
        )
    }

    /// The bar over the column list: the count, and Copy all names (which
    /// says what it copied for a moment).
    fn render_columns_bar(&self, d: &TableDetails, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let n = d.columns.len();
        let count = format!("{} column{}", fmt::count(n as u64), if n == 1 { "" } else { "s" });
        let action: AnyElement = match &self.copied_names {
            Some((copied, _)) => h_flex()
                .id("inspector-copied-names")
                .test_support()
                .h(rems(1.5))
                .px_2()
                .gap_1p5()
                .text_xs()
                .font_weight(gpui_kit::FontWeight::MEDIUM)
                .text_color(theme.success)
                .child(Icon::new(AppIcon::Copied).xsmall())
                .child(format!("Copied {} name{}", fmt::count(*copied as u64), if *copied == 1 { "" } else { "s" }))
                .into_any_element(),
            None => IconButton::labelled("inspector-copy-names", AppIcon::Copy, "Copy all names")
                .tooltip("Copy all column names, comma-separated")
                .when(n == 0, |b| b.disabled_because("no columns"))
                .on_click(cx.listener(|this, _, _, cx| this.copy_all_names(cx)))
                .into_any_element(),
        };
        h_flex()
            .flex_none()
            .h(jnana_ui::BAR_HEIGHT)
            .pl(rems(0.75))
            .pr(rems(0.375))
            .justify_between()
            .border_b_1()
            .border_color(theme.border)
            .child(div().text_xs().text_color(theme.muted_foreground).child(count))
            .child(action)
            .into_any_element()
    }

    /// The columns, only the rows in sight built (every row is one height).
    fn render_columns(&self, d: &TableDetails, cx: &mut Context<Self>) -> AnyElement {
        uniform_list("inspector-columns", d.columns.len(), cx.processor(|this, range, _, cx| this.column_rows(range, cx)))
            .size_full()
            .py(rems(0.375))
            .into_any_element()
    }

    fn column_rows(&self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(d) = self.details().cloned() else { return Vec::new() };
        let theme = cx.theme().clone();
        let muted = theme.muted_foreground;
        let mono = theme.mono_font_family.clone();
        let entity = cx.entity().downgrade();
        let can_insert = self.can_insert;
        d.columns[range.start.min(d.columns.len())..range.end.min(d.columns.len())]
            .iter()
            .map(|c| {
                let group: SharedString = format!("inspector-col-{}", c.name).into();
                let name = c.name.clone();
                let (copy_name, insert_name, click_name) = (name.clone(), name.clone(), name.clone());
                let (insert_entity, click_entity, menu_entity) = (entity.clone(), entity.clone(), entity.clone());
                let key = if c.primary_key {
                    "PK"
                } else if d.is_foreign_key(&c.name) {
                    "FK"
                } else {
                    ""
                };
                h_flex()
                    .id(ElementId::Name(group.clone()))
                    .test_support()
                    .group(group.clone())
                    .relative()
                    .w_full()
                    .h(rems(1.75))
                    .px(rems(0.75))
                    .gap_2()
                    .text_sm()
                    .hover(|style| style.bg(theme.list_hover))
                    // Double-clicking a column puts its name in the editor;
                    // where there is none (a table tab, phase 22), it opens
                    // Edit schema on that column (phase 35).
                    .on_click(move |event, _, cx| {
                        if event.click_count() == 2 {
                            _ = click_entity.update(cx, |this, cx| {
                                if can_insert {
                                    this.insert_name(&click_name, cx)
                                } else {
                                    this.edit_schema(Some(click_name.clone().into()), cx)
                                }
                            });
                        }
                    })
                    .child(
                        div()
                            .flex_none()
                            .w(rems(1.))
                            .text_size(rems(0.625))
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .text_color(theme.warning)
                            .child(key),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(c.name.clone()))
                    // A long type gives way before the name does. Both give
                    // way to the row's actions while it is hovered.
                    .child(
                        div()
                            .flex_none()
                            .max_w(relative(0.45))
                            .truncate()
                            .font_family(mono.clone())
                            .text_xs()
                            .text_color(muted)
                            .group_hover(group.clone(), |style| style.invisible())
                            .child(c.data_type.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .w(rems(3.25))
                            .text_right()
                            .text_xs()
                            .text_color(muted)
                            .group_hover(group.clone(), |style| style.invisible())
                            .child(if c.nullable { "null" } else { "not null" }),
                    )
                    .child(
                        h_flex()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .right(rems(0.375))
                            .gap_0p5()
                            .invisible()
                            .group_hover(group.clone(), |style| style.visible())
                            .child(
                                IconButton::new(format!("inspector-copy-name-{}", c.name), AppIcon::Copy, format!("Copy name {}", c.name))
                                    .tooltip("Copy name")
                                    .on_click(move |_, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(copy_name.clone()));
                                    }),
                            )
                            .when(can_insert, |row| {
                                row.child(
                                    IconButton::new(format!("inspector-insert-{}", c.name), AppIcon::Insert, format!("Insert {} at the cursor", c.name))
                                        .tooltip("Insert at cursor\nor double-click the name")
                                        .on_click(move |_, _, cx| {
                                            _ = insert_entity.update(cx, |this, cx| this.insert_name(&insert_name, cx));
                                        }),
                                )
                            }),
                    )
                    .when_some(c.default.clone(), |this, default| {
                        let tip: SharedString = format!("{} · default {default}", c.name).into();
                        this.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                    })
                    .context_menu(move |menu, _, _| {
                        let insert = menu_entity.clone();
                        let (copy_name, insert_name) = (name.clone(), name.clone());
                        let menu = menu.item(PopupMenuItem::new("Copy name").on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy_name.clone()));
                        }));
                        if !can_insert {
                            return menu;
                        }
                        menu.item(PopupMenuItem::new("Insert at cursor").on_click(move |_, _, cx| {
                            _ = insert.update(cx, |this, cx| this.insert_name(&insert_name, cx));
                        }))
                    })
                    .into_any_element()
            })
            .collect()
    }

    fn block(id: String, cx: &App) -> gpui_kit::Stateful<gpui_kit::Div> {
        v_flex()
            .id(ElementId::Name(id.into()))
            .gap(rems(0.375))
            .px(rems(0.75))
            .py(rems(0.625))
            .border_b_1()
            .border_color(cx.theme().border)
    }

    fn render_indexes(&self, d: &TableDetails, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let mono = theme.mono_font_family.clone();
        if d.indexes.is_empty() {
            return div().p_3().text_sm().text_color(muted).child("No indexes").into_any_element();
        }
        v_flex()
            .children(d.indexes.iter().map(|ix| {
                Self::block(format!("inspector-index-{}", ix.name), cx)
                    .child(
                        h_flex()
                            .gap_2()
                            .child(div().flex_1().min_w_0().truncate().font_family(mono.clone()).text_xs().child(ix.name.clone()))
                            .children(ix.size_bytes.map(|b| div().flex_none().text_xs().text_color(muted).child(fmt::bytes(b)))),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .text_xs()
                            .text_color(muted)
                            .child(jnana_ui::system::Tag::new(ix.kind_label()).tone(jnana_ui::Tone::Normal))
                            .children(ix.method.clone().map(|m| div().flex_none().child(m)))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(mono.clone())
                                    .child(format!("({})", ix.columns)),
                            ),
                    )
            }))
            .into_any_element()
    }

    fn render_constraints(&self, d: &TableDetails, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let mono = theme.mono_font_family.clone();
        if d.listed_constraints().next().is_none() {
            return div()
                .p_3()
                .text_sm()
                .text_color(muted)
                .child("No constraints")
                .into_any_element();
        }
        v_flex()
            .children(d.listed_constraints().map(|c| {
                Self::block(format!("inspector-constraint-{}", c.name), cx)
                    .child(
                        h_flex()
                            .gap_2()
                            .child(jnana_ui::system::Tag::new(c.kind.label()).tone(jnana_ui::Tone::Normal))
                            .child(div().flex_1().min_w_0().truncate().font_family(mono.clone()).text_xs().child(c.name.clone())),
                    )
                    .child(
                        div()
                            .font_family(mono.clone())
                            .text_xs()
                            .line_height(rems(1.))
                            .text_color(muted)
                            .children(c.definition.lines().map(|l| div().child(l.to_string()))),
                    )
            }))
            .into_any_element()
    }

    fn render_ddl(&self, d: &TableDetails, cx: &mut Context<Self>) -> AnyElement {
        let reading = !self.has(DetailsPart::Ddl);
        let composed = self
            .object
            .as_ref()
            .and_then(|o| self.connections.read(cx).profile(o.0))
            .is_some_and(|p| p.engine.capabilities().ddl_source == jnana_db::DdlSource::Composed);
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let bar = h_flex()
            .flex_none()
            .h(jnana_ui::BAR_HEIGHT)
            .pl(rems(0.75))
            .pr(rems(0.375))
            .gap_1()
            .text_xs()
            .text_color(muted)
            .border_b_1()
            .border_color(theme.border)
            .child(div().flex_1().min_w_0().truncate().child(match d.ddl {
                _ if reading => "Reading the server’s definition…",
                // PostgreSQL has no DDL function: Jnana composes it.
                Ok(_) if composed => "Built from the catalog",
                Ok(_) => "The server’s own definition",
                Err(_) => "Definition unavailable",
            }))
            .child(
                Button::new("inspector-copy-ddl")
                    .ghost()
                    .xsmall()
                    .label("Copy")
                    .disabled(d.ddl.is_err() || reading)
                    .on_click(cx.listener(|this, _, _, cx| this.copy_ddl(cx))),
            )
            .child(
                Button::new("inspector-open-ddl")
                    .ghost()
                    .xsmall()
                    .label("Open in tab")
                    .disabled(d.ddl.is_err() || reading)
                    .on_click(cx.listener(|this, _, _, cx| this.open_ddl(cx))),
            );
        let body = match &d.ddl {
            _ if reading => LoadingRow::new("Loading DDL…").id("inspector-ddl-loading").into_any_element(),
            Ok(_) => div()
                .flex_1()
                .min_h_0()
                .bg(theme.background)
                .child(Editor::new(&self.ddl).readonly(true).bordered(false).h(relative(1.)))
                .into_any_element(),
            Err(e) => div().p_3().text_xs().text_color(theme.danger).child(e.clone()).into_any_element(),
        };
        v_flex().flex_1().min_h_0().child(bar).child(body).into_any_element()
    }

    fn render_footer(&self, d: &TableDetails, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        let mut first = Vec::new();
        if let Some(n) = d.row_estimate {
            first.push(format!("{} rows", fmt::estimate(n)));
        }
        if let Some(b) = d.size_bytes {
            first.push(fmt::bytes(b));
        }
        let refs = d.references();
        v_flex()
            .flex_none()
            .gap_1()
            .px(rems(0.75))
            .py(rems(0.625))
            .text_xs()
            .text_color(theme.muted_foreground)
            .border_t_1()
            .border_color(theme.border)
            .when(!first.is_empty(), |this| this.child(MetaLine::new("inspector-footer-facts").items(first)))
            .when(!refs.is_empty(), |this| this.child(div().truncate().child(format!("References {}", refs.join(", ")))))
    }
}

/// Test support (feature `test-support`): details as if they had loaded,
/// for the headless UI suite, which has no database.
#[cfg(any(test, feature = "test-support"))]
impl Inspector {
    pub fn show_loaded(&mut self, connection: Uuid, details: TableDetails, cx: &mut Context<Self>) {
        let object: InspectedObject = (connection, details.schema.clone().into(), details.name.clone().into());
        self.kind = details.kind;
        self.stale = false;
        self.blocked = None;
        let now = Instant::now();
        let mut entry = Entry::new(details.clone(), now);
        entry.store(&PartialDetails { details, parts: DetailsPart::ALL.to_vec() }, now);
        self.entries.insert(object.clone(), entry);
        self.object = Some(object);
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
        if self.stale {
            self.ensure(cx);
        }
        let part = self.tab.part();
        if part == DetailsPart::Ddl {
            let text = self.ddl_text().unwrap_or_default();
            if self.ddl_in_editor.as_deref() != Some(text.as_str()) {
                self.ddl.update(cx, |editor, cx| editor.set_value(text.clone(), window, cx));
                self.ddl_in_editor = Some(text);
            }
        }
        let theme = cx.theme();
        let (bg, fg) = (theme.sidebar, theme.sidebar_foreground);
        let header = self.render_header(cx).into_any_element();
        let message = self.render_message(cx);
        let details = self.details().cloned();
        let tabs = self.object.is_some().then(|| self.render_tabs(cx).into_any_element());
        let from_tab = self.object.is_some().then(|| self.render_from_tab(cx)).flatten();
        // The open tab's content once its part is read (the DDL tab shows its
        // own reading state); the footer has what the parts read so far tell.
        let content_shown = message.is_none() && details.is_some();
        let columns_bar = match (&details, self.tab) {
            (Some(d), InspectorTab::Columns) if content_shown => Some(self.render_columns_bar(d, cx)),
            _ => None,
        };
        let (content, footer) = match &details {
            Some(d) if self.blocked.is_none() => {
                let content = content_shown.then(|| match self.tab {
                    InspectorTab::Columns => self.render_columns(d, cx),
                    InspectorTab::Indexes => self.render_indexes(d, cx),
                    InspectorTab::Constraints => self.render_constraints(d, cx),
                    InspectorTab::Ddl => self.render_ddl(d, cx),
                });
                let footer = (d.row_estimate.is_some() || d.size_bytes.is_some() || !d.references().is_empty())
                    .then(|| self.render_footer(d, cx).into_any_element());
                (content, footer)
            }
            _ => (None, None),
        };
        // The DDL editor and the column list scroll themselves.
        let scrolls_itself = matches!(self.tab, InspectorTab::Ddl | InspectorTab::Columns) && content.is_some();
        v_flex()
            .size_full()
            .min_w_0()
            .bg(bg)
            .text_color(fg)
            .child(header)
            .children(tabs)
            .children(from_tab)
            .children(columns_bar)
            .children(message)
            .children(content.map(|content| {
                if scrolls_itself {
                    v_flex().flex_1().min_h_0().child(content).into_any_element()
                } else {
                    div().id("inspector-body").flex_1().min_h_0().overflow_y_scroll().child(content).into_any_element()
                }
            }))
            .children(footer)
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
