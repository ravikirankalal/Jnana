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
//! connection is reloaded (DDL ran).

use std::sync::Arc;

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
use jnana_connections::{ConnStatus, Connections, ConnectionsEvent};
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
const COPIED_FOR: std::time::Duration = std::time::Duration::from_secs(2);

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
    Loading(#[allow(dead_code)] Task<()>),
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
    /// Reads the DDL after the rest of the details (`ddl_later`), so a slow
    /// `GET_DDL` does not hold back the columns.
    ddl_load: Option<Task<()>>,
    /// The object changed while following the tree's selection: load when
    /// next rendered, so a hidden pane sends nothing to the server.
    stale: bool,
    /// The table tab the details come from, named while a regular query tab
    /// is in front ("From tab orders, the last table tab you used").
    from_tab: Option<SharedString>,
    /// "Copied 7 names", shown in place of Copy all names for a moment.
    copied_names: Option<(usize, Task<()>)>,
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
            ddl_load: None,
            stale: false,
            from_tab: None,
            copied_names: None,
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
        let Some((id, _, _)) = self.object.clone() else { return };
        match event {
            // The explorer reloaded the tables (after DDL, or Refresh).
            ConnectionsEvent::SchemaChanged(changed) if *changed == id => {
                if self.connections.read(cx).schema(id).is_some() {
                    self.stale = true;
                    cx.notify();
                }
            }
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

    fn load(&mut self, cx: &mut Context<Self>) {
        self.stale = false;
        let Some((id, schema, name)) = self.object.clone() else { return };
        let connections = self.connections.read(cx);
        self.kind = connections
            .schema(id)
            .and_then(|s| s.find(&schema, &name).map(|o| o.kind))
            .unwrap_or(ObjectKind::Table);
        let Some(conn) = connections.connection(id) else {
            self.load = Load::Failed("Not connected".into());
            cx.notify();
            return;
        };
        let kind = self.kind;
        self.ddl_load = None;
        let details_conn = conn.clone();
        let fut = on_tokio(cx, async move { details_conn.table_details_quick(&schema, &name, kind).await });
        self.load = Load::Loading(cx.spawn(async move |this, cx| {
            let result = fut.await;
            _ = this.update(cx, |this, cx| {
                this.connections.update(cx, |c, cx| c.notify_activity(cx));
                match result {
                    Ok(details) => {
                        this.kind = details.kind;
                        let text = match &details.ddl {
                            Ok(ddl) => ddl.clone(),
                            Err(_) => String::new(),
                        };
                        if details.ddl_later {
                            this.load_ddl(conn, &details, cx);
                        }
                        this.load = Load::Ready(Arc::new(details));
                        this.pending_ddl = Some(text);
                    }
                    Err(e) => this.load = Load::Failed(format!("{e:#}").into()),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Reads the DDL that the details left out and puts it into them. A new
    /// `load` drops this task, so a late answer never lands on another object.
    fn load_ddl(&mut self, conn: Arc<jnana_db::Connection>, details: &TableDetails, cx: &mut Context<Self>) {
        let (schema, name, kind) = (details.schema.clone(), details.name.clone(), details.kind);
        let fut = on_tokio(cx, async move { conn.table_ddl(&schema, &name, kind).await });
        self.ddl_load = Some(cx.spawn(async move |this, cx| {
            let ddl = fut.await;
            _ = this.update(cx, |this, cx| {
                this.ddl_load = None;
                this.connections.update(cx, |c, cx| c.notify_activity(cx));
                if let Load::Ready(details) = &mut this.load {
                    let details = Arc::make_mut(details);
                    this.pending_ddl = Some(ddl.clone().unwrap_or_default());
                    details.ddl = ddl;
                    details.ddl_later = false;
                }
                cx.notify();
            });
        }));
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
            Load::Loading(_) => h_flex()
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
