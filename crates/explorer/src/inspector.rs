//! The inspector pane: details of one table or view (Columns, Indexes,
//! Constraints, DDL), at the right edge of the query tab area (⌘I).
//!
//! The shell mounts it under the query tab bar and calls [`Inspector::show`]
//! for the table of the table tab in front (or, with a regular tab in front,
//! of the last table tab used, naming it with [`Inspector::set_from_tab`]);
//! it emits [`InspectorEvent`] for what only the shell can do (open a query
//! tab, hide the pane, go to a tab, insert into the editor). Details load on the
//! connection's metadata side ([`jnana_db::Connection::table_details`]), so
//! they arrive while a statement runs; they reload when the schema of the
//! connection is reloaded (DDL ran, or Refresh). Details already read are
//! kept for a while ([`DetailsCache`]), so going back to a table shows them
//! without asking the server again.

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::base::TestSupportExt as _;

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, h_flex, v_flex,
    button::{Button, ButtonVariants as _},
    menu::{ContextMenuExt as _, PopupMenuItem},
    input::{Editor, EditorState},
    spinner::Spinner,
    tab::{Tab, TabBar},
};
use std::collections::HashMap;

use gpui_kit::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, ElementId, Entity, EventEmitter, Global,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Task, WeakEntity, Window, WindowId, div, prelude::FluentBuilder as _, relative, rems,
};
use jnana_connections::{ConnStatus, Connections, ConnectionsEvent, SchemaSnapshot};
use jnana_db::{ObjectKind, TableDetails, fmt};
use jnana_ui::{AppIcon, on_tokio};
use uuid::Uuid;

/// The object the inspector shows: connection, schema, name.
pub type InspectedObject = (Uuid, SharedString, SharedString);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InspectorEvent {
    /// DDL › Open in tab: open `sql` in a new query tab on `connection`,
    /// without running it.
    OpenSql { connection: Uuid, sql: String },
    /// The header's × was clicked: hide the pane.
    Close,
    /// "Go to tab": bring the table tab the details come from to the front.
    GoToTab,
    /// Insert `text` (a column name, quoted when it must be) into the editor
    /// of the tab in front, at its cursor.
    InsertText(String),
}

/// How long "Copied N names" stays before the button comes back.
const COPIED_FOR: Duration = Duration::from_secs(2);

/// How long details read from the server are shown again without asking it.
/// DDL run in Jnana and the explorer's Refresh drop them sooner (a new
/// schema snapshot); this bounds how stale changes made elsewhere can be.
const DETAILS_KEPT_FOR: Duration = Duration::from_secs(5 * 60);

/// How many tables' details are kept; the oldest go first.
const DETAILS_KEPT: usize = 32;

/// Details already read, per object, so switching between table tabs (or
/// tree rows) does not run the dictionary queries again each time.
#[derive(Default)]
struct DetailsCache(HashMap<InspectedObject, (Instant, Arc<TableDetails>)>);

impl DetailsCache {
    fn get(&self, object: &InspectedObject, now: Instant) -> Option<Arc<TableDetails>> {
        self.0
            .get(object)
            .filter(|(at, _)| now.saturating_duration_since(*at) < DETAILS_KEPT_FOR)
            .map(|(_, details)| details.clone())
    }

    /// Keeps `details` of `object`; replacing an entry keeps its read time,
    /// so the late DDL does not make the rest look fresher than it is.
    fn put(&mut self, object: InspectedObject, details: Arc<TableDetails>, now: Instant) {
        if let Some(entry) = self.0.get_mut(&object) {
            entry.1 = details;
            return;
        }
        self.0.retain(|_, (at, _)| now.saturating_duration_since(*at) < DETAILS_KEPT_FOR);
        while self.0.len() >= DETAILS_KEPT {
            let Some(oldest) = self.0.iter().min_by_key(|(_, (at, _))| *at).map(|(k, _)| k.clone()) else { break };
            self.0.remove(&oldest);
        }
        self.0.insert(object, (now, details));
    }

    fn forget_connection(&mut self, id: Uuid) {
        self.0.retain(|(conn, _, _), _| *conn != id);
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
}

enum Load {
    Idle,
    /// The details are being read (`Inspector::loads`).
    Loading,
    Ready(Arc<TableDetails>),
    Failed(SharedString),
}

pub struct Inspector {
    connections: Entity<Connections>,
    object: Option<InspectedObject>,
    /// From the cached schema until the details arrive.
    kind: ObjectKind,
    tab: InspectorTab,
    load: Load,
    ddl: Entity<EditorState>,
    /// DDL text to put in the editor at the next render (it needs the window).
    pending_ddl: Option<String>,
    /// Details being read, per object. Showing another object leaves them
    /// running (the server finishes the queries anyway): what they bring is
    /// kept, so going back is instant.
    loads: HashMap<InspectedObject, Task<()>>,
    /// DDL being read after the rest of the details (`ddl_later`), so a slow
    /// `GET_DDL` does not hold back the columns; per object, like `loads`.
    ddl_loads: HashMap<InspectedObject, Task<()>>,
    /// The object changed while following the tree's selection: load when
    /// next rendered, so a hidden pane sends nothing to the server.
    stale: bool,
    /// The table tab the details come from, named while a regular query tab
    /// is in front ("From tab orders, the last table tab you used").
    from_tab: Option<SharedString>,
    /// "Copied 7 names", shown in place of Copy all names for a moment.
    copied_names: Option<(usize, Task<()>)>,
    cache: DetailsCache,
    /// Per connection, the schema snapshot the inspector last saw (`None`:
    /// details were read before the tables were listed). A new snapshot
    /// replacing one means DDL or Refresh; the first one only lists what
    /// was already there.
    schemas_seen: HashMap<Uuid, Option<Arc<SchemaSnapshot>>>,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<InspectorEvent> for Inspector {}

impl Inspector {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let connections = Connections::global(cx);
        let ddl = cx.new(|cx| EditorState::new(window, cx).language("sql").line_number(false).soft_wrap(true));
        let subscriptions = vec![cx.subscribe(&connections, Self::on_connections_event)];
        Self {
            connections,
            object: None,
            kind: ObjectKind::Table,
            tab: InspectorTab::Columns,
            load: Load::Idle,
            ddl,
            pending_ddl: None,
            loads: HashMap::new(),
            ddl_loads: HashMap::new(),
            stale: false,
            from_tab: None,
            copied_names: None,
            cache: DetailsCache::default(),
            schemas_seen: HashMap::new(),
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
        self.load = Load::Idle;
        self.stale = true;
        cx.notify();
    }

    /// Shows `schema.name` of `connection`, loading its details. Showing the
    /// object already shown keeps what is loaded.
    pub fn show(&mut self, connection: Uuid, schema: SharedString, name: SharedString, cx: &mut Context<Self>) {
        let object = (connection, schema, name);
        if self.object.as_ref() == Some(&object) && !matches!(self.load, Load::Failed(_) | Load::Idle) {
            return;
        }
        if self.object.as_ref() != Some(&object) {
            self.from_tab = None;
        }
        self.object = Some(object);
        self.load(cx);
    }

    /// Shows the table of the query tab in front: `from_tab` names the table
    /// tab it comes from when a regular tab is in front. Loads when next
    /// rendered, so a hidden pane sends nothing to the server; the object
    /// already shown keeps what is loaded.
    pub fn present(&mut self, object: InspectedObject, from_tab: Option<SharedString>, cx: &mut Context<Self>) {
        self.from_tab = from_tab;
        if self.object.as_ref() != Some(&object) || matches!(self.load, Load::Failed(_)) {
            self.object = Some(object);
            self.load = Load::Idle;
            self.stale = true;
        }
        cx.notify();
    }

    pub fn object(&self) -> Option<&InspectedObject> {
        self.object.as_ref()
    }

    /// Names the table tab the details come from while another (regular)
    /// tab is in front; `None` when the shown table is the front tab's own.
    pub fn set_from_tab(&mut self, tab: Option<SharedString>, cx: &mut Context<Self>) {
        if self.from_tab != tab {
            self.from_tab = tab;
            cx.notify();
        }
    }

    /// The table tab named in the "From tab …" bar, if shown.
    pub fn from_tab(&self) -> Option<&SharedString> {
        self.from_tab.as_ref()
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
    fn insert_name(&mut self, name: &str, cx: &mut Context<Self>) {
        let engine = self
            .object
            .as_ref()
            .and_then(|o| self.connections.read(cx).profile(o.0).map(|p| p.engine))
            .unwrap_or(jnana_db::Engine::Postgres);
        cx.emit(InspectorEvent::InsertText(jnana_db::sql::quote_ident(name, engine)));
    }

    fn on_connections_event(&mut self, _: Entity<Connections>, event: &ConnectionsEvent, cx: &mut Context<Self>) {
        if let ConnectionsEvent::SchemaChanged(changed) = event {
            self.on_schema_changed(*changed, cx);
            return;
        }
        let Some((id, _, _)) = self.object.clone() else { return };
        match event {
            ConnectionsEvent::StatusChanged(changed) if *changed == id => {
                match self.connections.read(cx).status(id) {
                    ConnStatus::Connected if matches!(self.load, Load::Failed(_)) => {
                        self.stale = true;
                        cx.notify();
                    }
                    ConnStatus::Connected | ConnStatus::Connecting => {}
                    // The table stays (it is the query tab's), its details
                    // come back with the connection.
                    _ => {
                        self.load = Load::Failed("Not connected".into());
                        self.stale = false;
                        cx.notify();
                    }
                }
            }
            ConnectionsEvent::ProfilesChanged if self.connections.read(cx).profile(id).is_none() => {
                self.object = None;
                self.load = Load::Idle;
                cx.notify();
            }
            _ => {}
        }
    }

    /// The explorer stored or dropped the tables of connection `id`. A
    /// snapshot replacing another means DDL ran or Refresh was clicked: the
    /// details kept for `id` go, and the shown ones reload. The first
    /// snapshot (the tables listed after connecting) changes nothing the
    /// details were read from, so they stay unless the object turns out to
    /// be of another kind than assumed (a view taken for a table).
    fn on_schema_changed(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let Some(snapshot) = self.connections.read(cx).schema(id) else {
            // Disconnected: start afresh when it is back.
            self.schemas_seen.remove(&id);
            self.forget_connection(id);
            return;
        };
        let replaced = matches!(
            self.schemas_seen.insert(id, Some(snapshot.clone())),
            Some(Some(seen)) if !Arc::ptr_eq(&seen, &snapshot)
        );
        if replaced {
            self.forget_connection(id);
        }
        let Some((_, schema, name)) = self.object.clone().filter(|o| o.0 == id) else { return };
        let kind_differs = snapshot.find(&schema, &name).is_some_and(|o| o.kind != self.kind);
        if replaced || kind_differs {
            self.stale = true;
            cx.notify();
        }
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.stale = false;
        let Some(object) = self.object.clone() else { return };
        let (id, schema, name) = object.clone();
        let connections = self.connections.read(cx);
        let snapshot = connections.schema(id);
        self.kind = snapshot.as_ref().and_then(|s| s.find(&schema, &name).map(|o| o.kind)).unwrap_or(ObjectKind::Table);
        let Some(conn) = connections.connection(id) else {
            self.load = Load::Failed("Not connected".into());
            cx.notify();
            return;
        };
        // Only the first time: the snapshot events keep it current after.
        self.schemas_seen.entry(id).or_insert(snapshot);
        if let Some(details) = self.cache.get(&object, Instant::now()) {
            self.show_details(object, conn, details, cx);
            cx.notify();
            return;
        }
        self.load = Load::Loading;
        cx.notify();
        if self.loads.contains_key(&object) {
            // Still reading from an earlier visit: it shows them when done.
            return;
        }
        let kind = self.kind;
        let details_conn = conn.clone();
        let fut = on_tokio(cx, async move { details_conn.table_details_quick(&schema, &name, kind).await });
        let key = object.clone();
        let task = cx.spawn(async move |this, cx| {
            let result = fut.await;
            _ = this.update(cx, |this, cx| {
                this.loads.remove(&object);
                this.connections.update(cx, |c, cx| c.notify_activity(cx));
                let shown = this.object.as_ref() == Some(&object) && matches!(this.load, Load::Loading);
                match result {
                    Ok(details) if shown => this.show_details(object, conn, Arc::new(details), cx),
                    // Another object is shown now: keep these for when this one is again.
                    Ok(details) => this.cache.put(object, Arc::new(details), Instant::now()),
                    Err(e) if shown => this.load = Load::Failed(format!("{e:#}").into()),
                    Err(_) => {}
                }
                cx.notify();
            });
        });
        self.loads.insert(key, task);
    }

    /// Drops what was read (or is being read) on connection `id`.
    fn forget_connection(&mut self, id: Uuid) {
        self.cache.forget_connection(id);
        self.loads.retain(|(conn, _, _), _| *conn != id);
        self.ddl_loads.retain(|(conn, _, _), _| *conn != id);
    }

    /// Shows `details` of `object` (read just now, or kept) and keeps them;
    /// reads the DDL when they left it out.
    fn show_details(
        &mut self,
        object: InspectedObject,
        conn: Arc<jnana_db::Connection>,
        details: Arc<TableDetails>,
        cx: &mut Context<Self>,
    ) {
        self.kind = details.kind;
        self.pending_ddl = Some(details.ddl.clone().unwrap_or_default());
        if details.ddl_later {
            self.load_ddl(object.clone(), conn, &details, cx);
        }
        self.cache.put(object, details.clone(), Instant::now());
        self.load = Load::Ready(details);
    }

    /// Reads the DDL that the details of `object` left out and puts it into
    /// them: the shown ones when `object` is still shown, else the kept
    /// ones. A failed read is shown but not kept, so showing the table again
    /// retries it.
    fn load_ddl(
        &mut self,
        object: InspectedObject,
        conn: Arc<jnana_db::Connection>,
        details: &TableDetails,
        cx: &mut Context<Self>,
    ) {
        if self.ddl_loads.contains_key(&object) {
            return;
        }
        let (schema, name, kind) = (details.schema.clone(), details.name.clone(), details.kind);
        let fut = on_tokio(cx, async move { conn.table_ddl(&schema, &name, kind).await });
        let key = object.clone();
        let task = cx.spawn(async move |this, cx| {
            let ddl = fut.await;
            _ = this.update(cx, |this, cx| {
                this.ddl_loads.remove(&object);
                this.connections.update(cx, |c, cx| c.notify_activity(cx));
                let fill = |details: &mut Arc<TableDetails>| {
                    let details = Arc::make_mut(details);
                    details.ddl = ddl.clone();
                    details.ddl_later = false;
                };
                let now = Instant::now();
                if this.object.as_ref() == Some(&object)
                    && let Load::Ready(details) = &mut this.load
                {
                    fill(details);
                    this.pending_ddl = Some(ddl.clone().unwrap_or_default());
                    if ddl.is_ok() {
                        this.cache.put(object, details.clone(), now);
                    }
                } else if ddl.is_ok()
                    && let Some(mut kept) = this.cache.get(&object, now)
                {
                    fill(&mut kept);
                    this.cache.put(object, kept, now);
                }
                cx.notify();
            });
        });
        self.ddl_loads.insert(key, task);
    }

    fn details(&self) -> Option<&Arc<TableDetails>> {
        match &self.load {
            Load::Ready(d) => Some(d),
            _ => None,
        }
    }

    fn ddl_text(&self) -> Option<String> {
        self.details().filter(|d| !d.ddl_later).and_then(|d| d.ddl.clone().ok())
    }

    fn copy_ddl(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.ddl_text() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn open_ddl(&mut self, cx: &mut Context<Self>) {
        if let (Some(text), Some((connection, _, _))) = (self.ddl_text(), self.object.clone()) {
            cx.emit(InspectorEvent::OpenSql { connection, sql: text });
        }
    }

    // ---------------------------------------------------------------------
    // Rendering
    // ---------------------------------------------------------------------

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        let (name, meta) = match &self.object {
            Some((_, schema, name)) => (name.clone(), SharedString::from(format!("{schema} · {}", self.kind.label()))),
            None => ("Details".into(), SharedString::default()),
        };
        h_flex()
            .flex_none()
            .h(jnana_ui::BAR_HEIGHT)
            .pl(rems(0.75))
            .pr(rems(0.375))
            .gap_2()
            .justify_between()
            .border_b_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .when(self.object.is_some(), |this| {
                        this.child(Icon::new(AppIcon::for_object(self.kind)).small().text_color(muted))
                    })
                    .child(div().flex_none().max_w(relative(0.7)).truncate().text_sm().font_weight(gpui_kit::FontWeight::SEMIBOLD).child(name))
                    .child(div().min_w_0().truncate().text_xs().text_color(muted).child(meta)),
            )
            .child(
                Button::new("inspector-close")
                    .ghost()
                    .xsmall()
                    .icon(AppIcon::Close)
                    .tooltip("Close details")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(InspectorEvent::Close))),
            )
    }

    fn render_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let details = self.details().cloned();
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
            .child(Tab::new().small().label("Indexes").children(count(details.as_ref().map(|d| d.indexes.len()))))
            .child(
                Tab::new()
                    .small()
                    .label("Constraints")
                    .children(count(details.as_ref().map(|d| d.listed_constraints().count()))),
            )
            .child(Tab::new().small().label("DDL"))
            .on_click(move |ix, _, cx| {
                if let Some(tab) = InspectorTab::ALL.get(*ix).copied() {
                    _ = entity.update(cx, |this, cx| {
                        this.tab = tab;
                        cx.notify();
                    });
                }
            })
    }

    /// A short muted message in the body: empty, loading or failed.
    fn render_message(&self, cx: &App) -> Option<AnyElement> {
        let theme = cx.theme();
        let muted = theme.muted_foreground;
        Some(match &self.load {
            Load::Idle if self.object.is_some() => return None,
            Load::Idle => div()
                .p_3()
                .text_sm()
                .text_color(muted)
                .child("Select a table to see its details.")
                .into_any_element(),
            Load::Loading => h_flex()
                .p_3()
                .gap_2()
                .child(Spinner::new().xsmall())
                .child(div().text_sm().text_color(muted).child("Loading details…"))
                .into_any_element(),
            Load::Failed(e) => v_flex()
                .p_3()
                .gap_1()
                .child(
                    h_flex()
                        .gap_1p5()
                        .text_sm()
                        .child(Icon::new(AppIcon::Error).small().text_color(theme.danger))
                        .child("Couldn’t load details"),
                )
                .child(div().text_xs().text_color(theme.danger).child(e.clone()))
                .into_any_element(),
            Load::Ready(_) => return None,
        })
    }

    /// "From tab orders, the last table tab you used" and Go to tab, under
    /// the inspector's tabs while a regular query tab is in front.
    fn render_from_tab(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tab = self.from_tab.clone()?;
        let theme = cx.theme();
        Some(
            h_flex()
                .id("inspector-from-tab")
                .test_support()
                .flex_none()
                .h(jnana_ui::BAR_HEIGHT)
                .pl(rems(0.75))
                .pr(rems(0.375))
                .gap_2()
                .justify_between()
                .text_xs()
                .text_color(theme.muted_foreground)
                .bg(theme.sidebar_accent)
                .border_b_1()
                .border_color(theme.border)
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
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(InspectorEvent::GoToTab))),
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
            None => Button::new("inspector-copy-names")
                .ghost()
                .xsmall()
                .icon(AppIcon::Copy)
                .label("Copy all names")
                .tooltip("Copy all column names, comma-separated")
                .disabled(n == 0)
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

    fn render_columns(&self, d: &TableDetails, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let muted = theme.muted_foreground;
        let mono = theme.mono_font_family.clone();
        let entity = cx.entity().downgrade();
        v_flex()
            .py(rems(0.375))
            .children(d.columns.iter().map(|c| {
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
                    .h(rems(1.75))
                    .px(rems(0.75))
                    .gap_2()
                    .text_sm()
                    .hover(|style| style.bg(theme.list_hover))
                    // Double-clicking a column puts its name in the editor.
                    .on_click(move |event, _, cx| {
                        if event.click_count() == 2 {
                            _ = click_entity.update(cx, |this, cx| this.insert_name(&click_name, cx));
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
                                Button::new(ElementId::Name(format!("inspector-copy-name-{}", c.name).into()))
                                    .ghost()
                                    .xsmall()
                                    .icon(AppIcon::Copy)
                                    .accessibility_label(format!("Copy name {}", c.name))
                                    .tooltip("Copy name")
                                    .on_click(move |_, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(copy_name.clone()));
                                    }),
                            )
                            .child(
                                Button::new(ElementId::Name(format!("inspector-insert-{}", c.name).into()))
                                    .ghost()
                                    .xsmall()
                                    .icon(AppIcon::Insert)
                                    .accessibility_label(format!("Insert {} at the cursor", c.name))
                                    .tooltip("Insert at cursor\nor double-click the name")
                                    .on_click(move |_, _, cx| {
                                        _ = insert_entity.update(cx, |this, cx| this.insert_name(&insert_name, cx));
                                    }),
                            ),
                    )
                    .when_some(c.default.clone(), |this, default| {
                        let tip: SharedString = format!("{} · default {default}", c.name).into();
                        this.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                    })
                    .context_menu(move |menu, _, _| {
                        let insert = menu_entity.clone();
                        let (copy_name, insert_name) = (name.clone(), name.clone());
                        menu.item(PopupMenuItem::new("Copy name").on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy_name.clone()));
                        }))
                        .item(PopupMenuItem::new("Insert at cursor").on_click(move |_, _, cx| {
                            _ = insert.update(cx, |this, cx| this.insert_name(&insert_name, cx));
                        }))
                    })
            }))
            .into_any_element()
    }

    /// The small uppercase tag of an index or constraint kind.
    fn pill(text: &'static str, cx: &App) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .flex_none()
            .px(rems(0.375))
            .rounded(theme.radius)
            .bg(theme.muted)
            .text_color(theme.foreground)
            .text_size(rems(0.625))
            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
            .child(text)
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
                            .child(Self::pill(ix.kind_label(), cx))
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
                .child("No foreign key, check or unique constraints")
                .into_any_element();
        }
        v_flex()
            .children(d.listed_constraints().map(|c| {
                Self::block(format!("inspector-constraint-{}", c.name), cx)
                    .child(
                        h_flex()
                            .gap_2()
                            .child(Self::pill(c.kind.label(), cx))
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
        let composed = self
            .object
            .as_ref()
            .and_then(|o| self.connections.read(cx).profile(o.0))
            .is_some_and(|p| p.engine == jnana_db::Engine::Postgres);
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
                _ if d.ddl_later => "Reading the server’s definition…",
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
                    .disabled(d.ddl.is_err() || d.ddl_later)
                    .on_click(cx.listener(|this, _, _, cx| this.copy_ddl(cx))),
            )
            .child(
                Button::new("inspector-open-ddl")
                    .ghost()
                    .xsmall()
                    .label("Open in tab")
                    .disabled(d.ddl.is_err() || d.ddl_later)
                    .on_click(cx.listener(|this, _, _, cx| this.open_ddl(cx))),
            );
        let body = match &d.ddl {
            _ if d.ddl_later => h_flex()
                .p_3()
                .gap_2()
                .text_xs()
                .text_color(muted)
                .child(Spinner::new().xsmall())
                .child("Loading DDL…")
                .into_any_element(),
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
            .when(!first.is_empty(), |this| this.child(first.join(" · ")))
            .when(!refs.is_empty(), |this| this.child(div().truncate().child(format!("References {}", refs.join(", ")))))
    }
}

/// Test support (feature `test-support`): details as if they had loaded,
/// for the headless UI suite, which has no database.
#[cfg(any(test, feature = "test-support"))]
impl Inspector {
    pub fn show_loaded(&mut self, connection: Uuid, details: TableDetails, cx: &mut Context<Self>) {
        self.object = Some((connection, details.schema.clone().into(), details.name.clone().into()));
        self.kind = details.kind;
        self.stale = false;
        self.pending_ddl = details.ddl.clone().ok();
        self.load = Load::Ready(Arc::new(details));
        cx.notify();
    }
}

impl Render for Inspector {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.stale {
            self.load(cx);
        }
        if let Some(text) = self.pending_ddl.take() {
            self.ddl.update(cx, |editor, cx| editor.set_value(text, window, cx));
        }
        let theme = cx.theme();
        let (bg, fg) = (theme.sidebar, theme.sidebar_foreground);
        let header = self.render_header(cx).into_any_element();
        let message = self.render_message(cx);
        let details = self.details().cloned();
        let tabs = self.object.is_some().then(|| self.render_tabs(cx).into_any_element());
        let from_tab = self.object.is_some().then(|| self.render_from_tab(cx)).flatten();
        let columns_bar = match (&details, self.tab) {
            (Some(d), InspectorTab::Columns) => Some(self.render_columns_bar(d, cx)),
            _ => None,
        };
        let (content, footer) = match &details {
            Some(d) => {
                let content = match self.tab {
                    InspectorTab::Columns => self.render_columns(d, cx),
                    InspectorTab::Indexes => self.render_indexes(d, cx),
                    InspectorTab::Constraints => self.render_constraints(d, cx),
                    InspectorTab::Ddl => self.render_ddl(d, cx),
                };
                let footer = (d.row_estimate.is_some() || d.size_bytes.is_some() || !d.references().is_empty())
                    .then(|| self.render_footer(d, cx).into_any_element());
                (Some(content), footer)
            }
            None => (None, None),
        };
        let ddl = self.tab == InspectorTab::Ddl && details.is_some();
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
                if ddl {
                    // The editor scrolls itself.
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

    fn details(name: &str) -> Arc<TableDetails> {
        Arc::new(TableDetails {
            schema: "S".into(),
            name: name.into(),
            kind: ObjectKind::Table,
            columns: Vec::new(),
            indexes: Vec::new(),
            constraints: Vec::new(),
            ddl: Ok(String::new()),
            ddl_later: false,
            row_estimate: None,
            size_bytes: None,
        })
    }

    fn object(conn: Uuid, name: &str) -> InspectedObject {
        (conn, "S".into(), SharedString::from(name.to_string()))
    }

    #[test]
    fn kept_details_come_back_until_they_are_too_old() {
        let (conn, t0) = (Uuid::new_v4(), Instant::now());
        let mut cache = DetailsCache::default();
        cache.put(object(conn, "A"), details("A"), t0);
        assert_eq!(cache.get(&object(conn, "A"), t0 + Duration::from_secs(60)).unwrap().name, "A");
        assert!(cache.get(&object(conn, "B"), t0).is_none());
        assert!(cache.get(&object(conn, "A"), t0 + DETAILS_KEPT_FOR).is_none());
    }

    #[test]
    fn replacing_details_keeps_their_read_time() {
        let (conn, t0) = (Uuid::new_v4(), Instant::now());
        let mut cache = DetailsCache::default();
        cache.put(object(conn, "A"), details("A"), t0);
        cache.put(object(conn, "A"), details("A2"), t0 + Duration::from_secs(240));
        let late = t0 + DETAILS_KEPT_FOR + Duration::from_secs(1);
        assert!(cache.get(&object(conn, "A"), late).is_none(), "the late DDL did not refresh the rest");
        assert_eq!(cache.get(&object(conn, "A"), t0).unwrap().name, "A2");
    }

    #[test]
    fn the_oldest_go_first_and_a_connection_forgets_only_its_own() {
        let (a, b, t0) = (Uuid::new_v4(), Uuid::new_v4(), Instant::now());
        let mut cache = DetailsCache::default();
        for i in 0..DETAILS_KEPT {
            cache.put(object(a, &format!("T{i}")), details("T"), t0 + Duration::from_millis(i as u64));
        }
        let later = t0 + Duration::from_secs(1);
        cache.put(object(b, "X"), details("X"), later);
        assert_eq!(cache.0.len(), DETAILS_KEPT);
        assert!(cache.get(&object(a, "T0"), later).is_none(), "the oldest went");
        assert!(cache.get(&object(a, "T1"), later).is_some());
        cache.forget_connection(a);
        assert_eq!(cache.0.len(), 1);
        assert!(cache.get(&object(b, "X"), later).is_some());
    }
}
