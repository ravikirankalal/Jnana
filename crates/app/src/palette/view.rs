//! The palette window content (board "Palette component" of the phase 5b
//! canvas): the search box with its scope chip, the scope tabs, the result
//! list, the preview pane and the footer, plus the row's actions panel (⌘K
//! inside the palette).
//!
//! Keyboard: ↑↓ move, ↵ the row's default action, ⌘↵ its secondary one,
//! Tab / ⇧Tab the scope, ⌫ on an empty box (or with no results) drops the
//! scope chip, ⌘K the actions panel, ⌘C copies the row's SQL or name, Esc
//! closes the panel, then the palette.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Selectable as _, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    kbd::Kbd,
    scroll::ScrollableElement as _,
    switch::Switch,
    v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, ElementId, Entity, EntityId, FocusHandle, Focusable as _, FontWeight,
    Hsla, InteractiveElement as _, IntoElement, Keystroke, ParentElement as _, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledText, HighlightStyle, Subscription, Task, WeakEntity, Window,
    actions, div, prelude::FluentBuilder as _, rems,
};
use jnana_connections::{CatalogEvent, ConnectionRegistry, SchemaCatalog};
use jnana_db::{DetailsPart, Environment, History, MetaError, MetaRequest, MetaSlot, ObjectKind, QueryKey};
use jnana_query::QueryTab;
use jnana_ui::AppIcon;
use jnana_ui::actions::QUERY_CONTEXT;
use uuid::Uuid;

use super::actions::{self, RowAction, actions_for};
use super::commands::{PaletteCommand, Route};
use super::index::{self, Item, Kind, Row, Scope, Target};
use jnana_db::fuzzy as matcher;
use super::memory::{self, Memory};
use super::preview::{self, Preview, PreviewContext, TableInfo};
use super::sources::{self, FileEntry, OpenTabs, RecentQuery};
use super::sql_hl::{self, PreviewLine, QueryHl};
use crate::workspace::Workspace;

/// The palette's key context.
pub const CONTEXT: &str = "Palette";

/// Recent queries highlighted per frame at most, besides the selected one
/// and the preview: more than the list shows at once, a few ms of work.
const HL_PER_FRAME: usize = 16;

actions!(palette, [
    /// Move the selection up (or in the actions panel).
    SelectPrev,
    /// Move the selection down.
    SelectNext,
    /// The selected row's default action (↵).
    Confirm,
    /// The selected row's secondary action (⌘↵).
    ConfirmSecondary,
    /// The next scope (Tab).
    NextScope,
    /// The previous scope (⇧Tab).
    PrevScope,
    /// Drop the scope chip (⌫ on an empty box).
    RemoveScope,
    /// Open or close the selected row's actions (⌘K inside the palette).
    ToggleActions,
    /// Close the actions panel; with none open, the palette closes.
    CloseActions,
    /// Copy the selected row's SQL, path or name (⌘C with nothing selected
    /// in the box).
    CopyRow,
    /// Scan again for databases (⌘R in the Connections scope).
    ScanAgain,
    /// ⌘N: the Connections scope; inside it, the New connection dialog.
    NewConnectionHere,
]);

mod conns;
mod queries;

use queries::run_strip;

/// The kind as the Top hit names it.
fn kind_word(item: &Item) -> &'static str {
    match (&item.kind, &item.target) {
        (Kind::Table, Target::Table { object: ObjectKind::View, .. }) => "View",
        (Kind::Table, Target::Table { object: ObjectKind::MaterializedView, .. }) => "Materialized view",
        (Kind::Table, _) => "Table",
        (Kind::QueryTab, _) => "Query tab",
        (Kind::ConnTab, _) => "Connection tab",
        (Kind::Conn, _) => "Connection",
        (Kind::Query, _) => "Query",
        (Kind::File, _) => "File",
        (Kind::Scratch, _) => "Scratch file",
        (Kind::Action, _) => "Action",
    }
}

type TableKey = (Uuid, SharedString, SharedString);

pub struct PaletteView {
    workspace: WeakEntity<Workspace>,
    input: Entity<InputState>,
    scope: Scope,
    open: Rc<OpenTabs>,
    /// The query tabs by id, for their SQL and Copy.
    tabs: HashMap<EntityId, Entity<QueryTab>>,
    commands: Rc<Vec<PaletteCommand>>,
    items: Vec<Item>,
    files: Vec<FileEntry>,
    /// Where recent queries come from.
    history: Option<Arc<History>>,
    /// Recent queries: the newest when the palette opened, plus what typed
    /// searches found in History since.
    queries: Vec<RecentQuery>,
    /// Texts already searched in History this opening.
    searched: HashSet<String>,
    search_task: Option<Task<()>>,
    /// Recent queries: the distinct results History keeps, once counted.
    kept: HashMap<QueryKey, u64>,
    kept_task: Option<Task<()>>,
    memory: Memory,
    now: i64,
    rows: Vec<Row>,
    /// Positions of the selectable rows in `rows`.
    selectable: Vec<usize>,
    /// Index into `selectable`.
    selected: usize,
    /// The actions panel is open, with this entry selected.
    panel: Option<usize>,
    scroll: ScrollHandle,
    /// Tables' details, read once per opening.
    details: HashMap<TableKey, TableInfo>,
    details_task: Option<Task<()>>,
    slot: MetaSlot,
    /// Files' text, read once per opening. Stored only once read: a read
    /// dropped because the selection moved on leaves nothing behind, so the
    /// file is read again when it is selected again.
    texts: HashMap<PathBuf, String>,
    /// Recent queries from a file: the line their statement starts on in
    /// it (`None`: edited away), read like `texts`.
    statement_lines: sources::Spots,
    spots_task: Option<Task<()>>,
    /// Queries: "Show Jnana's reads" is on.
    jnana_reads: bool,
    text_task: Option<Task<()>>,
    _files_task: Option<Task<()>>,
    /// Highlights this frame may still make (`sql_hl` keeps them); the
    /// rest show plain until a later frame.
    hl: sql_hl::Budget,
    /// The selected tab's or file's preview lines highlighted, by a hash of
    /// the theme and the lines.
    text_hl: RefCell<Option<(u64, Rc<Vec<PreviewLine>>)>>,
    /// The preview's SQL box, scrolled back to the top for each new
    /// selection (`preview_for`: the item it last showed).
    preview_scroll: ScrollHandle,
    preview_for: RefCell<Option<String>>,
    first_render: bool,
    /// The Connections scope: the selected row's key and place in its
    /// group, kept there by the next rebuild (rows arriving live).
    pin: Option<(String, usize)>,
    /// A scan was running when the rows were last laid out.
    scanning: bool,
    /// Opened for a terminal (⌃` with no connection open): picking a
    /// connection opens a terminal on it. This palette only.
    for_terminal: bool,
    _subscriptions: Vec<Subscription>,
}

impl PaletteView {
    pub fn new(
        workspace: WeakEntity<Workspace>,
        open: OpenTabs,
        commands: Vec<PaletteCommand>,
        scope: Scope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(scope.placeholder()));
        let memory = memory::memory(cx);
        let now = memory::now_secs();
        let commands = Rc::new(commands);
        // One indexed read per query, a few hundred at most: fast enough to
        // have the Recent view whole on the first frame.
        let history = sources::history(cx);
        let queries = history.as_deref().map(|h| sources::recent_queries(h, sources::QUERIES)).unwrap_or_default();
        let mut items = sources::gather(&open, &commands, &queries, &sources::Spots::new(), &memory, now, cx);
        sources::front_only(&mut items, open.active);
        let tabs = open.connections.iter().flat_map(|c| c.tabs.iter()).map(|t| (t.entity_id(), t.clone())).collect();
        let roots = sources::file_roots(&open, cx);
        let view = cx.entity().downgrade();
        let mut subscriptions = vec![
            cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::Change) {
                    this.text_changed(window, cx);
                }
            }),
            // A catalog read finished (one this opening asked for, or a DDL
            // reload): its tables join the list.
            cx.subscribe(&SchemaCatalog::global(cx), |this, _, event: &CatalogEvent, cx| {
                let CatalogEvent::Changed { connection, .. } = event;
                if this.open.is_open(*connection) {
                    this.rebuild_items(cx);
                }
            }),
            // ⌫ with no results drops the scope too (the empty state says
            // so), wherever the cursor is; with text selected it deletes
            // the selection as usual, and the scope stays.
            cx.intercept_keystrokes(move |event, window, cx| {
                let k = &event.keystroke;
                if k.key != "backspace" || k.modifiers.modified() {
                    return;
                }
                let Some(view) = view.upgrade() else { return };
                let drop = {
                    let this = view.read(cx);
                    this.input.read(cx).focus_handle(cx).is_focused(window)
                        && this.chip().is_some()
                        && this.selectable.is_empty()
                        && !this.input.read(cx).value().is_empty()
                        && this.input.read(cx).selected_range().is_empty()
                };
                if drop {
                    view.update(cx, |this, cx| this.set_scope(Scope::All, window, cx));
                    cx.stop_propagation();
                }
            }),
        ];
        // Found connections arrive, sign in, are forgotten: the Connections
        // rows follow live.
        if let Some(discovery) = jnana_connections::Discovery::try_global(cx) {
            subscriptions.push(cx.subscribe(&discovery, |this, _, _: &jnana_connections::DiscoveryEvent, cx| {
                this.connections_changed(cx);
            }));
        }
        subscriptions.push(cx.observe(&ConnectionRegistry::global(cx), |this, _, cx| this.connections_changed(cx)));
        // Groups (phase 11f): a fold redraws the rows; a move, a rename or a
        // new group changes the connections.
        subscriptions.push(cx.subscribe(&jnana_connections::ProfileStore::global(cx), |this, _, event: &jnana_connections::ProfileEvent, cx| {
            if matches!(event, jnana_connections::ProfileEvent::Folded) {
                let keep = this.selected_key();
                this.rebuild_rows(keep, cx);
            } else {
                this.connections_changed(cx);
            }
        }));
        // ← → fold the selected group in Connections while the box is empty
        // (the input keeps them otherwise).
        let fold_view = cx.entity().downgrade();
        subscriptions.push(cx.intercept_keystrokes(move |event, window, cx| {
            let k = &event.keystroke;
            let fold = match k.key.as_str() {
                "left" => true,
                "right" => false,
                _ => return,
            };
            if k.modifiers.modified() {
                return;
            }
            let Some(view) = fold_view.upgrade() else { return };
            let target = {
                let this = view.read(cx);
                (this.input.read(cx).focus_handle(cx).is_focused(window)
                    && this.scope == Scope::Connections
                    && this.input.read(cx).value().is_empty())
                .then(|| this.fold_target(cx))
                .flatten()
            };
            if let Some(path) = target {
                view.update(cx, |this, cx| this.fold(&path, fold, cx));
                cx.stop_propagation();
            }
        }));
        let files_task = cx.spawn(async move |this, cx| {
            let found = cx.background_spawn(async move { sources::walk(roots) }).await;
            _ = this.update(cx, |this, cx| {
                this.files = found;
                this.rebuild_items(cx);
            });
        });
        let mut this = Self {
            workspace,
            input,
            scope,
            open: Rc::new(open),
            tabs,
            commands,
            items,
            files: Vec::new(),
            history,
            queries,
            searched: HashSet::new(),
            search_task: None,
            kept: HashMap::new(),
            kept_task: None,
            memory,
            now,
            rows: Vec::new(),
            selectable: Vec::new(),
            selected: 0,
            panel: None,
            scroll: ScrollHandle::new(),
            details: HashMap::new(),
            details_task: None,
            slot: MetaSlot::new(),
            texts: HashMap::new(),
            statement_lines: HashMap::new(),
            spots_task: None,
            jnana_reads: false,
            text_task: None,
            _files_task: Some(files_task),
            hl: sql_hl::Budget::default(),
            text_hl: RefCell::default(),
            preview_scroll: ScrollHandle::new(),
            preview_for: RefCell::default(),
            first_render: true,
            pin: None,
            scanning: false,
            for_terminal: false,
            _subscriptions: subscriptions,
        };
        this.rebuild_rows(None, cx);
        this.read_spots(cx);
        this
    }

    /// Makes this palette one opened for a terminal: picking a connection
    /// (saved or open) opens a terminal on it instead of its usual open.
    pub fn set_for_terminal(&mut self, for_terminal: bool) {
        self.for_terminal = for_terminal;
    }

    /// Reads the files queries ran from, in the background, for where each
    /// statement is now and the name above it (phase 12: "month_end.sql:12").
    fn read_spots(&mut self, cx: &mut Context<Self>) {
        let mut wanted: HashMap<PathBuf, Vec<(SharedString, jnana_db::Engine)>> = HashMap::new();
        for q in &self.queries {
            let Some(path) = q.file.as_ref().filter(|p| p.is_file()) else { continue };
            let sql = SharedString::from(q.summary.text.clone());
            if !self.statement_lines.contains_key(&(path.clone(), sql.clone())) {
                wanted.entry(path.clone()).or_default().push((sql, sources::engine_of(q.summary.connection, cx)));
            }
        }
        if wanted.is_empty() {
            return;
        }
        self.spots_task = Some(cx.spawn(async move |this, cx| {
            let found = cx
                .background_spawn(async move {
                    let mut out: Vec<((PathBuf, SharedString), Option<sources::Spot>)> = Vec::new();
                    // A few dozen files at most, each read once.
                    for (path, sqls) in wanted.into_iter().take(64) {
                        let Ok(text) = std::fs::read_to_string(&path) else { continue };
                        for (sql, engine) in sqls {
                            let spot = sources::spot_in(&text, &sql, engine);
                            out.push(((path.clone(), sql), spot));
                        }
                    }
                    out
                })
                .await;
            _ = this.update(cx, |this, cx| {
                this.statement_lines.extend(found);
                this.rebuild_items(cx);
            });
        }));
    }

    pub fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.read(cx).focus_handle(cx)
    }

    /// The query, without the scope's prefix.
    fn query(&self, cx: &App) -> String {
        let text = self.input.read(cx).value().to_string();
        if self.scope == Scope::Help { String::new() } else { text }
    }

    /// The scope shown as a chip in the box.
    fn chip(&self) -> Option<Scope> {
        Some(self.scope).filter(|s| !matches!(s, Scope::All | Scope::Help))
    }

    // ------------------------------------------------------------------
    // State
    // ------------------------------------------------------------------

    /// Everything again (a catalog arrived, the files were found), keeping
    /// the selected item selected.
    fn rebuild_items(&mut self, cx: &mut Context<Self>) {
        let keep = self.selected_key();
        let mut items = sources::gather(&self.open, &self.commands, &self.queries, &self.statement_lines, &self.memory, self.now, cx);
        let names = sources::connection_names(cx);
        items.extend(sources::file_items(&self.files, &names, &self.memory, self.now));
        sources::front_only(&mut items, self.open.active);
        self.items = items;
        self.rebuild_rows(keep, cx);
    }

    /// The connections again (a scan found one, a sign-in ended, one was
    /// forgotten, a session changed), keeping the selected row where it is.
    fn connections_changed(&mut self, cx: &mut Context<Self>) {
        let keep = self.selected_key();
        if self.scope == Scope::Connections
            && let Some(&row) = self.selectable.get(self.selected)
            && let (Some(item), Some(at)) = (self.rows[row].item(), index::place_in_group(&self.items, &self.rows, row))
        {
            self.pin = Some((self.items[item].key.clone(), at));
        }
        let fresh = sources::connection_items(&self.open, &self.memory, cx);
        // The registry notifies on every session event: only a change to
        // what the rows show rebuilds them.
        let same = {
            let old: Vec<&Item> = self.items.iter().filter(|i| i.kind == Kind::Conn).collect();
            old.len() == fresh.len() && old.iter().zip(&fresh).all(|(a, b)| *a == b)
        };
        // Scanning starts or ends: the found group counts "so far" or not.
        let scanning = jnana_connections::Discovery::try_global(cx).is_some_and(|d| d.read(cx).progress().running);
        if same && scanning == self.scanning {
            self.pin = None;
            cx.notify();
            return;
        }
        self.items.retain(|i| i.kind != Kind::Conn);
        self.items.extend(fresh);
        self.rebuild_rows(keep, cx);
    }

    /// The rows for the scope and query; selects the item with key `keep`
    /// when it is still listed, else the first row that isn't the tab you
    /// are on.
    fn rebuild_rows(&mut self, keep: Option<String>, cx: &mut Context<Self>) {
        let query = self.query(cx);
        let front = ConnectionRegistry::global(cx).read(cx).active();
        let scanning = jnana_connections::Discovery::try_global(cx).is_some_and(|d| d.read(cx).progress().running);
        self.scanning = scanning;
        let folders = {
            let store = jnana_connections::ProfileStore::global(cx);
            let store = store.read(cx);
            store.groups().into_iter().map(|(g, _)| { let folded = store.is_folded(&g); (g, folded) }).collect()
        };
        let live = index::Live { scanning, folders, pin: self.pin.take(), jnana_reads: self.jnana_reads };
        let before = self.selected_item().map(|i| i.key.clone());
        self.rows = index::rows_with(&self.items, self.scope, &query, &self.memory, self.now, front, &live);
        self.selectable = index::selectable(&self.rows);
        self.selected = keep
            .and_then(|key| {
                self.selectable.iter().position(|&r| match &self.rows[r] {
                    Row::Folder { path, .. } => key == folder_key(path),
                    row => row.item().is_some_and(|i| self.items[i].key == key),
                })
            })
            .unwrap_or_else(|| index::first_pick(&self.items, &self.rows, &self.selectable));
        // The actions panel stays open over the same row.
        if self.selected_item().map(|i| &i.key) != before.as_ref() {
            self.panel = None;
        }
        self.scroll_to_selected();
        self.load_preview(cx);
        cx.notify();
    }

    fn text_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.input.read(cx).value().to_string();
        match index::split_prefix(&text) {
            Some((Scope::Help, _)) if matches!(self.scope, Scope::All | Scope::Help) => {
                // "?" lists the prefixes and stays in the box.
                self.scope = Scope::Help;
            }
            Some((Scope::Help, _)) => {}
            Some((scope, rest)) => {
                // A typed prefix becomes the chip.
                let rest = rest.to_string();
                self.scope = scope;
                self.sync_placeholder(window, cx);
                self.input.update(cx, |input, cx| input.set_value(rest, window, cx));
            }
            None if self.scope == Scope::Help => self.scope = Scope::All,
            None => {}
        }
        self.rebuild_rows(None, cx);
        self.search_history(cx);
    }

    /// Searches History for the typed text (All and Recent queries), so
    /// queries older than those read at opening are found too; what it
    /// finds joins the list.
    fn search_history(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.scope, Scope::All | Scope::Queries) {
            return;
        }
        let text = self.query(cx).trim().to_string();
        if text.is_empty() || self.searched.contains(&text) {
            return;
        }
        let Some(history) = self.history.clone() else { return };
        self.search_task = Some(cx.spawn(async move |this, cx| {
            // Typing on replaces this search before it reads.
            cx.background_executor().timer(Duration::from_millis(150)).await;
            let words = text.clone();
            let found = cx.background_spawn(async move { sources::search_queries(&history, &words, sources::SEARCHED) }).await;
            _ = this.update(cx, |this, cx| {
                this.searched.insert(text);
                if sources::merge_queries(&mut this.queries, found) {
                    this.rebuild_items(cx);
                    this.read_spots(cx);
                }
            });
        }));
    }

    /// Counts the results History keeps for a recent query's runs, once per
    /// query and opening (the preview's History line).
    fn load_kept(&mut self, key: QueryKey, cx: &mut Context<Self>) {
        if self.kept.contains_key(&key) {
            return;
        }
        let Some(history) = self.history.clone() else { return };
        self.kept_task = Some(cx.spawn(async move |this, cx| {
            // Arrowing through the list counts only where it stops.
            cx.background_executor().timer(Duration::from_millis(120)).await;
            let kept = cx.background_spawn(async move { sources::kept_results(&history, key) }).await;
            _ = this.update(cx, |this, cx| {
                if let Some(n) = kept {
                    this.kept.insert(key, n);
                    cx.notify();
                }
            });
        }));
    }

    fn set_scope(&mut self, scope: Scope, window: &mut Window, cx: &mut Context<Self>) {
        let leaving_help = self.scope == Scope::Help;
        self.scope = scope;
        if leaving_help {
            self.input.update(cx, |input, cx| input.set_value("", window, cx));
        }
        self.sync_placeholder(window, cx);
        self.input.update(cx, |input, cx| input.focus(window, cx));
        self.rebuild_rows(None, cx);
    }

    fn sync_placeholder(&self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.scope.placeholder();
        self.input.update(cx, |input, cx| input.set_placeholder(text, window, cx));
    }

    fn selected_row(&self) -> Option<&Row> {
        self.selectable.get(self.selected).map(|&r| &self.rows[r])
    }

    fn selected_item(&self) -> Option<&Item> {
        self.selected_row().and_then(Row::item).map(|i| &self.items[i])
    }

    /// What keeps the selection across a rebuild: the item's key, or a
    /// group's (`folder_key`).
    fn selected_key(&self) -> Option<String> {
        match self.selected_row()? {
            Row::Folder { path, .. } => Some(folder_key(path)),
            row => row.item().map(|i| self.items[i].key.clone()),
        }
    }

    fn scroll_to_selected(&self) {
        let Some(&row) = self.selectable.get(self.selected) else { return };
        // The first row brings its group header into view too; the
        // Connections strip is the list's first child.
        let strip = usize::from(self.scope == Scope::Connections);
        self.scroll.scroll_to_item(if self.selected == 0 { 0 } else { row + strip });
    }

    fn move_selection(&mut self, down: bool, cx: &mut Context<Self>) {
        if let Some(ix) = self.panel {
            let len = self.selected_item().map(|i| actions_for(i).len()).unwrap_or(0);
            self.panel = Some(if down { (ix + 1).min(len.saturating_sub(1)) } else { ix.saturating_sub(1) });
            cx.notify();
            return;
        }
        if self.selectable.is_empty() {
            return;
        }
        self.selected = if down { (self.selected + 1).min(self.selectable.len() - 1) } else { self.selected.saturating_sub(1) };
        self.scroll_to_selected();
        self.load_preview(cx);
        cx.notify();
    }

    /// Reads what the selected row's preview needs and the palette doesn't
    /// have yet: a table's details (on its UI connection), a file's text,
    /// where a recent query's statement is in its file.
    fn load_preview(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.selected_item().cloned() else { return };
        match item.target {
            Target::Table { connection, schema, name, object, .. } => {
                let key: TableKey = (connection, schema.clone(), name.clone());
                if self.details.contains_key(&key) {
                    return;
                }
                let Some(source) = ConnectionRegistry::global(cx).read(cx).metadata(connection) else {
                    self.details.insert(key, TableInfo { failed: Some("Not connected".into()), ..Default::default() });
                    return;
                };
                let slot = self.slot;
                self.details_task = Some(cx.spawn(async move |this, cx| {
                    // Arrowing through the list reads only where it stops.
                    cx.background_executor().timer(Duration::from_millis(120)).await;
                    let mut info = TableInfo::default();
                    let mut read: Vec<DetailsPart> = Vec::new();
                    for part in [DetailsPart::Columns, DetailsPart::Indexes, DetailsPart::Constraints] {
                        if read.contains(&part) {
                            continue;
                        }
                        let ticket = source.table_details_part(&schema, &name, object, part, MetaRequest::now(Some(slot)));
                        match ticket.await {
                            Ok(partial) => {
                                let d = &partial.details;
                                for p in &partial.parts {
                                    match p {
                                        DetailsPart::Columns => {
                                            info.columns = Some(d.columns.clone());
                                            info.row_estimate = d.row_estimate;
                                        }
                                        DetailsPart::Indexes => {
                                            info.indexes = Some(d.indexes.len());
                                            info.size_bytes = d.size_bytes;
                                        }
                                        DetailsPart::Constraints => {
                                            info.constraints =
                                                Some(d.constraints.iter().map(|c| (c.kind, c.columns.clone())).collect());
                                        }
                                        DetailsPart::Ddl => {}
                                    }
                                }
                                read.extend(partial.parts.iter().copied());
                            }
                            // Another table was selected: its read replaced this one.
                            Err(MetaError::Superseded) => return,
                            Err(e) => {
                                info.failed = Some(e.to_string().into());
                                break;
                            }
                        }
                    }
                    _ = this.update(cx, |this, cx| {
                        this.details.insert(key, info);
                        cx.notify();
                    });
                }));
            }
            Target::File { path, .. } => {
                if self.texts.contains_key(&path) {
                    return;
                }
                self.text_task = Some(cx.spawn(async move |this, cx| {
                    let read_path = path.clone();
                    let text = cx
                        .background_spawn(async move {
                            use std::io::Read as _;
                            let mut buf = Vec::new();
                            let file = std::fs::File::open(&read_path)?;
                            file.take(8 * 1024).read_to_end(&mut buf)?;
                            Ok::<_, std::io::Error>(String::from_utf8_lossy(&buf).to_string())
                        })
                        .await
                        .unwrap_or_default();
                    _ = this.update(cx, |this, cx| {
                        this.texts.insert(path, text);
                        cx.notify();
                    });
                }));
            }
            Target::Query { key, .. } => {
                self.load_kept(key, cx);
                let Some(path) = item.target.live_file().map(Path::to_path_buf) else { return };
                let Target::Query { sql, .. } = &item.target else { return };
                let key = (path, sql.clone());
                if self.statement_lines.contains_key(&key) {
                    return;
                }
                let engine = sources::engine_of(item.connection.unwrap_or_default(), cx);
                self.text_task = Some(cx.spawn(async move |this, cx| {
                    let (read_path, sql) = (key.0.clone(), key.1.clone());
                    let line = cx
                        .background_spawn(async move {
                            let text = std::fs::read_to_string(&read_path).ok()?;
                            sources::spot_in(&text, &sql, engine)
                        })
                        .await;
                    _ = this.update(cx, |this, cx| {
                        this.statement_lines.insert(key, line);
                        cx.notify();
                    });
                }));
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------------
    // Actions
    // ------------------------------------------------------------------

    fn on_select_prev(&mut self, _: &SelectPrev, _: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(false, cx);
    }

    fn on_select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(true, cx);
    }

    fn on_confirm(&mut self, _: &Confirm, window: &mut Window, cx: &mut Context<Self>) {
        let action = match (self.panel, self.selected_item()) {
            (Some(ix), Some(item)) => actions_for(item).get(ix).map(|e| e.action).unwrap_or(RowAction::Primary),
            _ => RowAction::Primary,
        };
        self.run(action, window, cx);
    }

    fn on_confirm_secondary(&mut self, _: &ConfirmSecondary, window: &mut Window, cx: &mut Context<Self>) {
        self.run(RowAction::Secondary, window, cx);
    }

    fn on_next_scope(&mut self, _: &NextScope, window: &mut Window, cx: &mut Context<Self>) {
        self.set_scope(self.scope.step(true), window, cx);
    }

    fn on_prev_scope(&mut self, _: &PrevScope, window: &mut Window, cx: &mut Context<Self>) {
        self.set_scope(self.scope.step(false), window, cx);
    }

    fn on_remove_scope(&mut self, _: &RemoveScope, window: &mut Window, cx: &mut Context<Self>) {
        if self.chip().is_some() {
            self.set_scope(Scope::All, window, cx);
        } else {
            cx.propagate();
        }
    }

    fn on_toggle_actions(&mut self, _: &ToggleActions, _: &mut Window, cx: &mut Context<Self>) {
        self.panel = match self.panel {
            Some(_) => None,
            None if self.selected_item().is_some() && !index::is_empty_state(&self.rows) => Some(0),
            None => None,
        };
        cx.notify();
    }

    fn on_close_actions(&mut self, _: &CloseActions, _: &mut Window, cx: &mut Context<Self>) {
        if self.panel.take().is_some() {
            cx.notify();
        } else {
            cx.propagate();
        }
    }

    fn on_copy_row(&mut self, _: &CopyRow, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_item().is_some_and(|i| actions_for(i).iter().any(|e| e.action == RowAction::Copy)) {
            self.run(RowAction::Copy, window, cx);
        } else {
            cx.propagate();
        }
    }

    /// Runs `action` on the selected row: closes the palette, then goes
    /// where the row points.
    fn run(&mut self, action: RowAction, window: &mut Window, cx: &mut Context<Self>) {
        // A group's header: Enter folds or unfolds it.
        if let Some(Row::Folder { path, folded, .. }) = self.selected_row() {
            let (path, folded) = (path.clone(), *folded);
            self.fold(&path, !folded, cx);
            return;
        }
        if let Some(Row::Prefix(scope)) = self.selected_row() {
            let scope = *scope;
            self.input.update(cx, |input, cx| input.set_value("", window, cx));
            self.set_scope(scope, window, cx);
            return;
        }
        let Some(item) = self.selected_item().cloned() else { return };
        // ↵ (or a click) runs the row's default: Enter password… for a
        // connection without a password that works.
        let action = if action == RowAction::Primary { actions::default_action(&item) } else { action };
        if !actions_for(&item).iter().any(|e| e.action == action) {
            return;
        }
        let action = if self.for_terminal { actions::for_terminal(action, &item) } else { action };
        memory::record(&item.key, cx);
        // Scan for databases: the scan starts and the palette shows it in
        // its Connections scope.
        if let Target::Command(ix) = item.target
            && self.commands.get(ix).is_some_and(|c| matches!(c.route, Route::ScanForDatabases))
        {
            self.scan_again(cx);
            self.input.update(cx, |input, cx| input.set_value("", window, cx));
            self.set_scope(Scope::Connections, window, cx);
            return;
        }
        // Recent queries is this palette's own `!` scope: it stays open.
        if let Target::Command(ix) = item.target
            && self.commands.get(ix).is_some_and(|c| matches!(c.route, Route::RecentQueries))
        {
            self.input.update(cx, |input, cx| input.set_value("", window, cx));
            self.set_scope(Scope::Queries, window, cx);
            return;
        }
        window.close_dialog(cx);
        // Closing gives the keyboard back to what had it before the palette.
        let restored = window.focused(cx);
        actions::perform(action, &item, &self.commands, &self.tabs, self.workspace.clone(), window, cx);
        keep_landing_focus(restored, window, cx);
    }

    // ------------------------------------------------------------------
    // Rendering
    // ------------------------------------------------------------------

    fn render_input_row(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let chip = self.chip().map(|scope| {
            h_flex()
                .id("palette-chip")
                .test_support()
                .aria_label(SharedString::from(format!("Scope: {}", scope.label())))
                .flex_none()
                // 24px chip, as drawn.
                .h(rems(1.6))
                .px(rems(0.5333))
                .gap(rems(0.4))
                .rounded(theme.radius)
                .bg(jnana_ui::tokens::primary_tint(cx))
                .text_sm()
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.foreground)
                // Every scope wears its prefix ("! Queries", phase 12).
                .child(
                    div()
                        .font_family(theme.mono_font_family.clone())
                        .text_xs()
                        .text_color(theme.primary)
                        .child(scope.prefix().map(String::from).unwrap_or_default()),
                )
                .child(scope.label())
        });
        h_flex()
            .flex_none()
            // 48px, as drawn.
            .h(rems(3.2))
            .px(rems(1.0667))
            .gap_2()
            .child(Icon::new(AppIcon::Search).text_color(theme.muted_foreground))
            .children(chip)
            .child(div().flex_1().min_w_0().child(Input::new(&self.input).appearance(false).p_0().text_base()))
    }

    fn render_scopes(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let current = if self.scope == Scope::Help { Scope::All } else { self.scope };
        h_flex()
            .flex_none()
            // 36px, as drawn.
            .h(rems(2.4))
            .pl(rems(0.6667))
            .pr(rems(0.9333))
            .gap(rems(0.1333))
            .border_t_1()
            .border_b_1()
            .border_color(theme.border)
            .children(Scope::TABS.into_iter().map(|scope| {
                let selected = scope == current;
                Button::new(ElementId::Name(format!("palette-scope-{}", scope.label()).into()))
                    .ghost()
                    .xsmall()
                    .tab_stop(false)
                    .selected(selected)
                    .label(scope.label())
                    .when(!selected, |b| b.text_color(theme.muted_foreground))
                    .when_some(scope.prefix(), |b, p| {
                        b.child(
                            div()
                                .font_family(theme.mono_font_family.clone())
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(p.to_string()),
                        )
                    })
                    .on_click(cx.listener(move |this, _, window, cx| this.set_scope(scope, window, cx)))
            }))
            .child(div().flex_1())
            .child(self.render_scopes_end(cx))
    }

    /// The right end of the scope tabs: the prefixes, or in Queries the
    /// match count while typing and "Show Jnana's reads" otherwise (boards
    /// HistoryPalette, HistoryPaletteSearch).
    fn render_scopes_end(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        if self.scope == Scope::Queries {
            let typed = !self.query(cx).trim().is_empty();
            if typed {
                let n = index::query_count(&self.items, &self.rows);
                let text = if n == 1 { "1 match".to_string() } else { format!("{} matches", jnana_db::fmt::count(n as u64)) };
                return div().text_xs().text_color(theme.muted_foreground).child(text).into_any_element();
            }
            return Switch::new("palette-jnana-reads")
                .xsmall()
                .tab_stop(false)
                .checked(self.jnana_reads)
                .label("Show Jnana’s reads")
                .on_click(cx.listener(|this, checked: &bool, _, cx| {
                    this.jnana_reads = *checked;
                    let keep = this.selected_key();
                    this.rebuild_rows(keep, cx);
                }))
                .into_any_element();
        }
        h_flex()
            .gap(rems(0.4))
            .text_xs()
            .text_color(theme.muted_foreground)
            .child("All prefixes")
            .child(div().font_family(theme.mono_font_family.clone()).child("?"))
            .into_any_element()
    }

    fn render_rows(&self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let selected_row = self.selectable.get(self.selected).copied();
        self.rows
            .iter()
            .enumerate()
            .map(|(ix, row)| {
                let selected = Some(ix) == selected_row;
                match row {
                    Row::Header { label, conn, show_all } => self.render_header(label, conn.as_ref(), *show_all, cx),
                    Row::Top { item, hits } => self.render_top(ix, &self.items[*item], hits, cx),
                    Row::Item { item, hits, .. } if self.items[*item].kind == Kind::Conn => {
                        self.render_conn(ix, &self.items[*item], hits, selected, cx)
                    }
                    Row::Item { item, hits, .. } if self.items[*item].kind == Kind::Query => {
                        self.render_query_row(ix, &self.items[*item], hits, selected, cx)
                    }
                    Row::Section { label, after } => self.render_section(label, after, cx),
                    Row::Item { item, hits, with_conn } => {
                        self.render_item(ix, &self.items[*item], hits, *with_conn, selected, window, cx)
                    }
                    Row::Prefix(scope) => self.render_prefix(ix, *scope, selected, cx),
                    Row::Group { label, meta } => self.render_group(label, meta, cx),
                    Row::Folder { path, count, folded } => self.render_folder(ix, path, *count, *folded, selected, cx),
                    Row::NewConn { item } => self.render_new_conn(ix, &self.items[*item], selected, cx),
                    Row::Note { title, help } => v_flex()
                        .px(rems(0.5333))
                        .pt(rems(0.8))
                        .pb(rems(0.5333))
                        .gap(rems(0.2667))
                        .child(div().text_sm().font_weight(FontWeight::MEDIUM).text_color(cx.theme().foreground).child(title.clone()))
                        .child(div().text_xs().text_color(cx.theme().muted_foreground).child(help.clone()))
                        .into_any_element(),
                    // A line that tells what to type elsewhere: muted, not
                    // selectable, as the "Typed in the terminal" row is drawn.
                    Row::Hint { text, meta } => h_flex()
                        .flex_none()
                        // 32px, as drawn.
                        .h(rems(2.1333))
                        .px(rems(0.5333))
                        .gap(rems(0.5333))
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(Icon::new(AppIcon::Terminal).text_color(cx.theme().muted_foreground))
                        .child(div().flex_1().min_w_0().truncate().child(text.clone()))
                        .child(div().flex_none().text_xs().child(meta.clone()))
                        .into_any_element(),
                    Row::More { shown, total } => div()
                        .px(rems(0.5333))
                        .py(rems(0.4))
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child(format!(
                            "Showing {} of {} — keep typing to narrow",
                            jnana_db::fmt::count(*shown as u64),
                            jnana_db::fmt::count(*total as u64)
                        ))
                        .into_any_element(),
                }
            })
            .collect()
    }

    fn render_header(
        &self,
        label: &SharedString,
        conn: Option<&SharedString>,
        show_all: Option<(usize, Scope)>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        h_flex()
            .flex_none()
            // 24px, as drawn: the label sits on the bottom edge.
            .h(rems(1.6))
            .items_end()
            .justify_between()
            .px(rems(0.5333))
            .pb(rems(0.2667))
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme.muted_foreground)
            .child(
                h_flex()
                    .child(label.clone())
                    .when_some(conn, |this, conn| {
                        this.child(div().font_weight(FontWeight::NORMAL).child(format!(" · {conn}")))
                    }),
            )
            .when_some(show_all, |this, (count, scope)| {
                let prefix = scope.prefix().map(String::from).unwrap_or_default();
                let text = if count > index::RECENT_CAP { format!("Show all {count}") } else { "Show all".into() };
                this.child(
                    Button::new(ElementId::Name(format!("palette-show-all-{prefix}").into()))
                        .ghost()
                        .xsmall()
                        .compact()
                        .tab_stop(false)
                        .text_color(theme.primary)
                        .font_weight(FontWeight::MEDIUM)
                        .label(text)
                        .child(
                            div()
                                .font_family(theme.mono_font_family.clone())
                                .text_color(theme.muted_foreground)
                                .child(prefix.clone()),
                        )
                        .tooltip(format!("Show all (same as typing {prefix})"))
                        .on_click(cx.listener(move |this, _, window, cx| this.set_scope(scope, window, cx))),
                )
            })
            .into_any_element()
    }

    /// The row's name, with the matched characters in the accent colour.
    fn name_text(&self, label: &SharedString, hits: &[usize], cx: &App) -> StyledText {
        let hit = HighlightStyle { color: Some(cx.theme().primary), ..Default::default() };
        StyledText::new(label.clone()).with_highlights(matcher::byte_ranges(label, hits).into_iter().map(|r| (r, hit)))
    }

    /// A recent query's SQL in the editor's colours, made the first time a
    /// row or the preview shows it, again only when the theme changes.
    /// Within this frame's budget, unless `force` (the selected row, the
    /// preview); never before the shared highlighter is made, which
    /// `render` does on the next frame. `None`: shown plain for now.
    fn query_hl(&self, item: &Item, force: bool, cx: &App) -> Option<Rc<QueryHl>> {
        let Target::Query { key, sql, .. } = &item.target else { return None };
        let theme = cx.theme();
        if let Some(hl) = sql_hl::cached(key, theme) {
            return Some(hl);
        }
        self.hl.take(force, sql_hl::ready()).then(|| sql_hl::make(*key, sql, theme))
    }

    /// The selected tab's, scratch file's or .sql file's preview lines in
    /// the editor's colours, made once per text (one entry: only the
    /// selected item's preview shows). `None`: not SQL, or shown plain until
    /// the shared highlighter is made.
    fn text_hl(&self, item: &Item, lines: &[SharedString], cx: &App) -> Option<Rc<Vec<PreviewLine>>> {
        if !previews_sql(item) || lines.is_empty() {
            return None;
        }
        let theme = cx.theme();
        let key = {
            use std::hash::{Hash as _, Hasher as _};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            sql_hl::theme_id(theme).hash(&mut h);
            lines.hash(&mut h);
            h.finish()
        };
        let cached = self.text_hl.borrow().as_ref().filter(|(k, _)| *k == key).map(|(_, hl)| hl.clone());
        if cached.is_some() {
            return cached;
        }
        if !self.hl.take(true, sql_hl::ready()) {
            return None;
        }
        let hl = Rc::new(sql_hl::text_lines(lines, theme));
        *self.text_hl.borrow_mut() = Some((key, hl.clone()));
        Some(hl)
    }

    /// The row's name: a recent query's SQL in the editor's colours with the
    /// match laid over it (board 7.11), else the name with the matched
    /// characters in the accent colour.
    fn row_name(&self, item: &Item, hits: &[usize], selected: bool, cx: &App) -> StyledText {
        match self.query_hl(item, selected, cx) {
            // The hits are on the label: the same text, collapsed the same way.
            Some(hl) if hl.line == item.label => {
                let theme = cx.theme();
                let matches = matcher::byte_ranges(&hl.line, hits);
                let (text, styles) = sql_hl::row_line(&hl, &matches, hits, selected, theme.foreground, theme.muted_foreground);
                StyledText::new(text).with_highlights(styles)
            }
            _ => self.name_text(&item.label, hits, cx),
        }
    }

    fn row_id(item: &Item) -> ElementId {
        use std::hash::{Hash as _, Hasher as _};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        item.key.hash(&mut h);
        ElementId::from(("palette-row", h.finish() as usize))
    }

    fn on_row_click(&self, ix: usize, cx: &mut Context<Self>) -> impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static {
        cx.listener(move |this, _, window, cx| {
            if let Some(pos) = this.selectable.iter().position(|&r| r == ix) {
                this.selected = pos;
                this.panel = None;
                this.run(RowAction::Primary, window, cx);
            }
        })
    }

    fn render_top(&self, ix: usize, item: &Item, hits: &[usize], cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let selected = self.selectable.get(self.selected) == Some(&ix);
        let action = actions_for(item).first().map(|e| e.label.clone()).unwrap_or_default();
        let detail = item.detail_text(true);
        let detail = if detail.is_empty() { kind_word(item).to_string() } else { format!("{} · {detail}", kind_word(item)) };
        h_flex()
            .id(Self::row_id(item))
            .test_support()
            .aria_label(item.label.clone())
            .flex_none()
            // 40px, as drawn.
            .h(rems(2.6667))
            .mt(rems(0.2667))
            .px(rems(0.5333))
            .gap(rems(0.5333))
            .rounded(theme.radius)
            .when(selected, |this| this.bg(jnana_ui::tokens::primary_tint(cx)))
            .when(!selected, |this| this.hover(|s| s.bg(theme.list_hover)))
            .on_click(self.on_row_click(ix, cx))
            .child(Icon::new(item.icon).text_color(theme.foreground))
            .child(
                div()
                    .flex_none()
                    .text_base()
                    .text_color(theme.foreground)
                    .when(item.mono, |d| d.font_family(theme.mono_font_family.clone()).text_sm())
                    .child(self.row_name(item, hits, selected, cx)),
            )
            .when(item.open, |this| this.child(open_dot(&theme)))
            .child(div().min_w_0().truncate().text_xs().text_color(theme.muted_foreground).child(detail))
            .child(div().flex_1())
            .child(div().flex_none().text_xs().text_color(theme.muted_foreground).child(action))
            .child(keycap_for("enter", cx))
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_item(
        &self,
        ix: usize,
        item: &Item,
        hits: &[usize],
        with_conn: bool,
        selected: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let two_lines = !item.sub.is_empty();
        let in_tabs = self.scope == Scope::Tabs;
        // A connection row names its engine in `@`, else what it is.
        let detail = match item.kind {
            Kind::ConnTab if !in_tabs => SharedString::from("Connection tab"),
            _ => item.detail_text(with_conn),
        };
        let env = item.env.filter(|_| in_tabs && item.kind == Kind::ConnTab);
        let shortcut = match &item.target {
            Target::Command(c) => self.commands.get(*c).and_then(|c| shortcut(c, window)),
            _ => None,
        };
        let meta = item.meta.clone();
        let line1 = h_flex()
            // 18px, as drawn.
            .h(rems(1.2))
            .min_w_0()
            .gap(rems(0.4))
            .child(
                div()
                    .flex_shrink_1()
                    .min_w_0()
                    .truncate()
                    .text_color(theme.foreground)
                    .when(item.mono, |d| d.font_family(theme.mono_font_family.clone()).text_xs())
                    .child(self.row_name(item, hits, selected, cx)),
            )
            .when_some(env, |this, env| {
                let color = env_color(env, &theme);
                this.child(env_dot(color, &theme)).child(div().flex_none().text_xs().text_color(color).child(env.label()))
            })
            .when(item.open, |this| this.child(open_dot(&theme)))
            .when(!detail.is_empty(), |this| {
                this.child(div().flex_shrink_1().min_w_0().truncate().text_xs().text_color(theme.muted_foreground).child(detail))
            });
        let sub = item.sub_text(with_conn);
        h_flex()
            .id(Self::row_id(item))
            .test_support()
            .aria_label(item.label.clone())
            .flex_none()
            .px(rems(0.5333))
            .gap(rems(0.5333))
            .rounded(theme.radius)
            .map(|this| {
                if two_lines {
                    // 44px, icon and meta on the first line.
                    this.h(rems(2.9333)).items_start().pt(rems(0.3333))
                } else {
                    // 28px.
                    this.h(rems(1.8667)).items_center()
                }
            })
            .when(selected, |this| this.bg(jnana_ui::tokens::primary_tint(cx)))
            .when(!selected, |this| this.hover(|s| s.bg(theme.list_hover)))
            .on_click(self.on_row_click(ix, cx))
            .child(
                div()
                    .flex_none()
                    .when(two_lines, |d| d.mt(rems(0.1333)))
                    .child(Icon::new(item.icon).small().text_color(if selected { theme.foreground } else { theme.muted_foreground })),
            )
            .child(
                v_flex()
                    .flex_shrink_1()
                    .min_w_0()
                    .gap(rems(0.1333))
                    .child(line1)
                    .when(two_lines, |this| {
                        this.child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_xs()
                                .text_color(if item.bad { theme.danger } else { theme.muted_foreground })
                                .child(sub),
                        )
                    }),
            )
            .child(div().flex_1())
            .when(!meta.is_empty(), |this| {
                this.child(div().flex_none().h(rems(1.2)).text_xs().text_color(theme.muted_foreground).child(meta))
            })
            .children(shortcut)
            .into_any_element()
    }

    fn render_prefix(&self, ix: usize, scope: Scope, selected: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let prefix = scope.prefix().map(String::from).unwrap_or_default();
        h_flex()
            .id(ElementId::Name(format!("palette-prefix-{prefix}").into()))
            .test_support()
            .aria_label(SharedString::from(format!("{prefix} {}", scope.label())))
            .flex_none()
            .h(rems(1.8667))
            .px(rems(0.5333))
            .gap(rems(0.5333))
            .rounded(theme.radius)
            .when(selected, |this| this.bg(jnana_ui::tokens::primary_tint(cx)))
            .when(!selected, |this| this.hover(|s| s.bg(theme.list_hover)))
            .on_click(cx.listener(move |this, _, window, cx| {
                if let Some(pos) = this.selectable.iter().position(|&r| r == ix) {
                    this.selected = pos;
                    this.run(RowAction::Primary, window, cx);
                }
            }))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    // 20px box, as drawn.
                    .size(rems(1.3333))
                    .rounded(theme.radius)
                    .bg(theme.muted)
                    .font_family(theme.mono_font_family.clone())
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.primary)
                    .child(prefix),
            )
            .child(div().flex_none().text_color(theme.foreground).child(scope.label()))
            .child(div().min_w_0().truncate().text_xs().text_color(theme.muted_foreground).child(scope.description()))
            .into_any_element()
    }

    /// One line of help when nothing matches, pointing to another scope.
    fn render_empty(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let query = self.query(cx).trim().to_string();
        let names: Vec<String> = {
            let all = sources::connection_names(cx);
            self.open.order().iter().filter_map(|id| all.get(id).cloned()).collect()
        };
        let what = match self.scope {
            Scope::Tables if names.is_empty() => format!("No tables match “{query}”. Open a connection to search its tables."),
            Scope::Tables => format!("No tables match “{query}” in {}.", join_or(&names)),
            Scope::Actions => format!("No actions match “{query}”."),
            Scope::Tabs => format!("No tabs match “{query}”."),
            Scope::Connections => format!("No connections match “{query}”."),
            Scope::Files => format!("No files match “{query}”."),
            Scope::Queries => format!("No queries match “{query}”."),
            Scope::All | Scope::Help => format!("Nothing matches “{query}”."),
        };
        // Point to another scope: recent queries, or tables from there.
        let (other, other_words) = if self.scope == Scope::Queries { ('#', "tables") } else { ('!', "queries") };
        let help = if self.chip().is_some() {
            h_flex()
                .gap(rems(0.4))
                .child("Press")
                .child(keycap_for("backspace", cx))
                .child("to search everything, or start with")
                .child(keycap(other.to_string(), cx))
                .child(format!("to search {other_words}."))
        } else {
            h_flex().gap(rems(0.4)).child("Start with").child(keycap("?", cx)).child("to see the prefixes.")
        };
        v_flex()
            .id("palette-no-results")
            .test_support()
            .aria_label(SharedString::from(what.clone()))
            .gap(rems(0.5333))
            .px(rems(0.6667))
            .py(rems(1.2))
            .text_sm()
            .child(div().text_color(theme.foreground).child(what))
            .child(div().text_xs().text_color(theme.muted_foreground).child(help))
            .into_any_element()
    }

    fn preview(&self, cx: &App) -> Option<Preview> {
        let item = self.selected_item()?;
        let registry = ConnectionRegistry::global(cx).read(cx);
        let conn_id = match item.target {
            Target::Connection(id) => Some(id),
            _ => item.connection,
        };
        let table = match &item.target {
            Target::Table { connection, schema, name, .. } => self.details.get(&(*connection, schema.clone(), name.clone())),
            _ => None,
        };
        let (text, tab_file) = match &item.target {
            Target::File { path, .. } => (self.texts.get(path).cloned(), None),
            Target::Tab { id, .. } => match self.tabs.get(id) {
                Some(tab) => (
                    Some(tab.read(cx).sql(cx)),
                    crate::scripts::tab_file(tab, cx).map(|p| crate::scripts::display_path(&p)),
                ),
                None => (None, None),
            },
            _ => (None, None),
        };
        let pcx = PreviewContext {
            profile: conn_id.and_then(|id| registry.profile(id)),
            table,
            text: text.as_deref(),
            tab_file,
            statement_line: match &item.target {
                target @ Target::Query { sql, .. } => target
                    .live_file()
                    .and_then(|path| self.statement_lines.get(&(path.to_path_buf(), sql.clone())))
                    .map(|spot| spot.as_ref().map(|s| s.line)),
                _ => None,
            },
            kept: match &item.target {
                Target::Query { key, .. } => self.kept.get(key).copied(),
                _ => None,
            },
            now: self.now,
            local_now: chrono::Local::now(),
        };
        Some(preview::preview(item, &pcx))
    }

    /// What the palette shows, as plain data (debug builds: the automation
    /// driver's palette_read): the scope and text, each row (selectable rows
    /// numbered from 0 in `index`), the preview, the actions panel.
    #[cfg(debug_assertions)]
    pub(crate) fn snapshot(&self, cx: &App) -> serde_json::Value {
        use serde_json::json;
        let selected_row = self.selectable.get(self.selected).copied();
        let rows: Vec<serde_json::Value> = self
            .rows
            .iter()
            .enumerate()
            .map(|(r, row)| {
                let index = self.selectable.iter().position(|s| *s == r);
                let selected = selected_row == Some(r);
                match row {
                    Row::Header { label, conn, show_all } => {
                        json!({ "row": "header", "label": label, "connection": conn, "show_all": show_all.map(|(n, s)| json!({ "count": n, "scope": s.label() })) })
                    }
                    Row::Top { item, .. } | Row::Item { item, .. } => {
                        let i = &self.items[*item];
                        json!({
                            "row": if matches!(row, Row::Top { .. }) { "top" } else { "item" },
                            "index": index,
                            "selected": selected,
                            "kind": kind_word(i),
                            "label": i.label,
                            "detail": i.detail,
                            "sub": i.sub,
                            "meta": i.meta,
                            "connection": i.conn_name,
                            "open": i.open,
                            "current": i.current,
                            "favorite": i.favorite,
                            "status": i.conn.as_ref().and_then(super::conns::status_of).map(|s| s.text),
                            "open_conn": i.conn.as_ref().is_some_and(|c| c.group == super::conns::ConnGroup::Open),
                            "group": i.conn.as_ref().and_then(|c| c.folder.clone()),
                            "fresh": i.conn.as_ref().is_some_and(|c| c.fresh),
                            "query": i.q.as_ref().map(|q| json!({
                                "name": q.name.as_ref().map(|n| n.name.clone()),
                                "note": q.name.as_ref().and_then(|n| n.note()),
                                "comment": q.comment,
                                "place": q.place,
                                "write": q.write,
                                "runs": q.ticks.len(),
                                "open": q.open,
                            })),
                        })
                    }
                    Row::Prefix(scope) => json!({ "row": "prefix", "index": index, "selected": selected, "scope": scope.label() }),
                    Row::Group { label, meta } => json!({ "row": "group", "label": label, "meta": meta }),
                    Row::Section { label, after } => json!({ "row": "section", "label": label, "meta": after }),
                    Row::Folder { path, count, folded } => json!({ "row": "folder", "path": path, "count": count, "folded": folded }),
                    Row::NewConn { item } => {
                        json!({ "row": "new_connection", "index": index, "selected": selected, "label": self.items[*item].label })
                    }
                    Row::More { shown, total } => json!({ "row": "more", "shown": shown, "total": total }),
                    Row::Note { title, help } => json!({ "row": "note", "label": title, "detail": help }),
                    Row::Hint { text, meta } => json!({ "row": "hint", "label": text, "meta": meta }),
                }
            })
            .collect();
        let preview = self.scope.has_preview().then(|| self.preview(cx)).flatten().map(|p| {
            json!({
                "title": p.title,
                "connection": p.conn.as_ref().map(|(name, _)| name.clone()),
                "place": p.place,
                "sql": p.sql,
                "facts": p.facts.iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>(),
                "columns": p.columns.as_ref().map(|cs| cs.iter().map(|c| json!({ "key": c.key, "name": c.name, "type": c.data_type, "nullable": c.nullable })).collect::<Vec<_>>()),
                "columns_note": p.columns_note,
                "query_actions": p.query_actions.then(|| {
                    self.selected_item().map(|i| actions_for(i).iter().map(|e| e.label.clone()).collect::<Vec<_>>())
                }),
            })
        });
        let panel = self.panel.and_then(|selected| {
            let item = self.selected_item()?;
            let entries: Vec<serde_json::Value> = actions_for(item)
                .iter()
                .enumerate()
                .map(|(ix, e)| json!({ "index": ix, "label": e.label, "key": e.key, "selected": ix == selected }))
                .collect();
            Some(entries)
        });
        let strip = (self.scope == Scope::Connections).then(|| {
            let (lead, rest) = self.strip(cx).text();
            json!([lead, rest])
        });
        json!({
            "strip": strip,
            "scope": self.scope.label(),
            "query": self.query(cx),
            "text": self.input.read(cx).value().to_string(),
            "selected": self.selected,
            "selectable": self.selectable.len(),
            "rows": rows,
            "preview": preview,
            "actions_panel": panel,
        })
    }

    fn render_preview(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.scope.has_preview() || self.selectable.is_empty() {
            return None;
        }
        if let Some(item) = self.selected_item().filter(|i| i.kind == Kind::Conn) {
            return Some(self.render_conn_details(item, cx));
        }
        let theme = cx.theme().clone();
        let p = self.preview(cx)?;
        let item = self.selected_item()?;
        let shortcut = match &item.target {
            Target::Command(c) => self.commands.get(*c).and_then(|c| shortcut(c, window)),
            _ => None,
        };
        let mono = theme.mono_font_family.clone();
        let header = v_flex()
            .flex_none()
            .gap(rems(0.4))
            .pt(rems(0.9333))
            .px(rems(1.0667))
            .pb(rems(0.8))
            .border_b_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .min_w_0()
                    .gap_2()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(Icon::new(p.icon).small().text_color(theme.muted_foreground))
                    .child(div().min_w_0().truncate().child(p.title.clone())),
            )
            .child(
                h_flex()
                    .min_w_0()
                    .gap(rems(0.4))
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .when_some(p.conn.clone(), |this, (name, env)| {
                        let color = env.map(|e| env_color(e, &theme));
                        this.when_some(color, |this, c| this.child(env_dot(c, &theme)))
                            .child(div().flex_none().text_color(theme.foreground).child(name))
                            .when_some(env.zip(color), |this, (e, c)| this.child(div().flex_none().text_color(c).child(e.label())))
                            .when(!p.place.is_empty(), |this| this.child("·"))
                    })
                    .child(div().min_w_0().truncate().child(p.place.clone())),
            );
        let hl = self.query_hl(item, true, cx);
        // Tabs, scratch and .sql files: the shown lines in the editor's
        // colours too.
        let text_hl = if hl.is_none() { self.text_hl(item, &p.sql, cx) } else { None };
        // A long line wraps inside the box, so the whole statement shows
        // (board 7.11: the full SQL); the line cap counts source lines.
        let line_el = |line: &PreviewLine| {
            let styles = sql_hl::resolve(&line.toks, false, theme.muted_foreground);
            div()
                .w_full()
                .min_w_0()
                .text_color(if line.more { theme.muted_foreground } else { theme.foreground })
                .child(if line.text.is_empty() {
                    StyledText::new(" ")
                } else {
                    StyledText::new(line.text.clone()).with_highlights(styles)
                })
        };
        // A new selection starts its preview at the top.
        let key = Some(item.key.clone());
        if *self.preview_for.borrow() != key {
            self.preview_scroll.set_offset(Default::default());
            *self.preview_for.borrow_mut() = key;
        }
        // A query's `-- jnana:` (or other comment) line, which the
        // highlighted SQL doesn't have.
        let comment_line: Option<SharedString> = item
            .q
            .as_ref()
            .filter(|q| q.name.is_some() || q.comment.is_some())
            .and_then(|_| p.sql.first().cloned())
            .filter(|l| l.starts_with("--"));
        let sql = (!p.sql.is_empty()).then(|| {
            let lines = v_flex()
                .font_family(mono.clone())
                .text_xs()
                .map(|this| match (&hl, &text_hl) {
                    // A recent query: the whole statement in the editor's
                    // colours (board 7.11).
                    // Its name's comment line first, muted (phase 12).
                    (Some(hl), _) => this
                        .when_some(comment_line.clone(), |this, line| {
                            this.child(div().w_full().min_w_0().text_color(theme.muted_foreground).child(line))
                        })
                        .children(hl.lines.iter().map(|l| line_el(l))),
                    (None, Some(lines)) => this.children(lines.iter().map(|l| line_el(l))),
                    // Not SQL, or the highlighter is still being made.
                    (None, None) => this.children(p.sql.iter().map(|line| {
                        let comment = line.trim_start().starts_with("--") || line.starts_with('…');
                        div()
                            .w_full()
                            .min_w_0()
                            .text_color(if comment { theme.muted_foreground } else { theme.foreground })
                            .child(if line.is_empty() { SharedString::from(" ") } else { line.clone() })
                    })),
                });
            sql_box(lines, &self.preview_scroll, &theme)
        });
        let facts = v_flex()
            .gap(rems(0.4))
            .px(rems(1.0667))
            .py(rems(0.8))
            .text_xs()
            .children(p.facts.iter().map(|(k, v)| {
                h_flex()
                    .gap(rems(0.8))
                    .items_start()
                    // 84px label column, as drawn.
                    .child(div().w(rems(5.6)).flex_none().text_color(theme.muted_foreground).child(k.clone()))
                    .when(k.as_ref() == "Runs" && !p.ticks.is_empty(), |this| this.child(run_strip(&p.ticks, &theme)))
                    .child(div().flex_1().min_w_0().truncate().text_color(theme.foreground).child(v.clone()))
            }))
            .when_some(shortcut.filter(|_| item.kind == Kind::Action), |this, kbd| {
                this.child(
                    h_flex()
                        .gap(rems(0.8))
                        .child(div().w(rems(5.6)).flex_none().text_color(theme.muted_foreground).child("Shortcut"))
                        .child(kbd),
                )
            })
            // A query's actions as buttons, as drawn (phase 12).
            .when(p.query_actions, |this| this.child(self.render_query_actions(item, cx)));
        let columns = (item.kind == Kind::Table).then(|| {
            let count = p.columns.as_ref().map(|c| c.len().to_string()).unwrap_or_default();
            v_flex()
                .child(
                    h_flex()
                        .justify_between()
                        .px(rems(1.0667))
                        .pt(rems(0.6667))
                        .pb(rems(0.2667))
                        .border_t_1()
                        .border_color(theme.border)
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.muted_foreground)
                        .child("Columns")
                        .child(count),
                )
                .when_some(p.columns_note.clone(), |this, note| {
                    this.child(div().px(rems(1.0667)).py(rems(0.4)).text_xs().text_color(theme.muted_foreground).child(note))
                })
                .children(p.columns.clone().unwrap_or_default().into_iter().map(|c| {
                    h_flex()
                        // 26px, as drawn.
                        .h(rems(1.7333))
                        .flex_none()
                        .px(rems(1.0667))
                        .gap(rems(0.5333))
                        .text_sm()
                        .child(
                            div()
                                .w(rems(1.2))
                                .flex_none()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.warning)
                                .child(c.key),
                        )
                        .child(div().flex_1().min_w_0().truncate().child(c.name))
                        .child(div().flex_none().font_family(mono.clone()).text_xs().text_color(theme.muted_foreground).child(c.data_type))
                        .child(
                            div()
                                .w(rems(3.3333))
                                .flex_none()
                                .text_right()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(if c.nullable { "null" } else { "not null" }),
                        )
                }))
        });
        Some(
            v_flex()
                .id("palette-preview")
                .test_support()
                .aria_label(SharedString::from(format!("Preview: {}", p.title)))
                .flex_1()
                .min_w_0()
                // The pane's full height, so what overflows it scrolls.
                .h_full()
                .bg(theme.sidebar)
                .border_l_1()
                .border_color(theme.border)
                .map(|this| {
                    if columns.is_some() {
                        // A table: the whole pane scrolls (its columns).
                        this.overflow_y_scroll().child(header).child(facts).children(columns)
                    } else {
                        // SQL: its box scrolls between the header and the
                        // facts, which stay in view.
                        this.overflow_hidden()
                            .child(header.flex_none())
                            .children(sql)
                            .child(facts.flex_none())
                    }
                })
                .into_any_element(),
        )
    }

    fn render_footer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let help = matches!(self.selected_row(), Some(Row::Prefix(_)));
        // An empty state offers actions by name ("New connection"), with no
        // actions panel.
        let empty_state = index::is_empty_state(&self.rows);
        let entries = self.selected_item().map(actions_for).unwrap_or_default();
        let new_conn = matches!(self.selected_row(), Some(Row::NewConn { .. }));
        let primary: Option<SharedString> = if help {
            Some("Use prefix".into())
        } else if empty_state || new_conn {
            self.selected_item().map(|i| SharedString::from(i.label.trim_end_matches('…').to_string()))
        } else {
            entries.first().map(|e| e.short.map(SharedString::from).unwrap_or_else(|| e.label.clone()))
        };
        let secondary = entries
            .iter()
            .find(|e| e.action == RowAction::Secondary)
            .map(|e| e.short.map(SharedString::from).unwrap_or_else(|| e.label.clone()));
        let hint = |key: AnyElement, text: &'static str| h_flex().gap(rems(0.4)).child(key).child(text);
        h_flex()
            .flex_none()
            // 38px, as drawn.
            .h(rems(2.5333))
            .justify_between()
            .pl(rems(0.9333))
            .pr(rems(0.4))
            .text_xs()
            .text_color(theme.muted_foreground)
            .bg(theme.sidebar)
            .border_t_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .gap(rems(0.9333))
                    .child(hint(keycap("↑↓", cx), "Navigate"))
                    .child(hint(keycap_for("tab", cx), "Scope"))
                    // Board ConnGroups: ← → fold the group under the cursor.
                    .when(self.scope == Scope::Connections && self.rows.iter().any(|r| matches!(r, Row::Folder { .. })), |this| {
                        this.child(hint(keycap("←→", cx), "Fold a group"))
                    })
                    // As text: the ⎋ glyph reads like the history icon
                    // (DESIGN prefers text key hints).
                    .child(hint(keycap("esc", cx), "Close")),
            )
            .child(
                h_flex()
                    .gap(rems(0.2667))
                    .when_some(primary.clone(), |this, label| {
                        this.child(
                            Button::new("palette-primary")
                                .ghost()
                                .xsmall()
                                .tab_stop(false)
                                .font_weight(FontWeight::MEDIUM)
                                .label(label)
                                .child(keycap_for("enter", cx))
                                .on_click(cx.listener(|this, _, window, cx| this.run(RowAction::Primary, window, cx))),
                        )
                    })
                    .when_some(secondary, |this, label| {
                        this.child(
                            Button::new("palette-secondary")
                                .ghost()
                                .xsmall()
                                .tab_stop(false)
                                .label(label)
                                .child(keycap_for("secondary-enter", cx))
                                .on_click(cx.listener(|this, _, window, cx| this.run(RowAction::Secondary, window, cx))),
                        )
                    })
                    .when(primary.is_some() && !help && !empty_state, |this| {
                        this.child(div().mx(rems(0.2667)).h(rems(1.0667)).border_l_1().border_color(theme.border)).child(
                            Button::new("palette-actions")
                                .ghost()
                                .xsmall()
                                .tab_stop(false)
                                .selected(self.panel.is_some())
                                .label("Actions")
                                .child(keycap_for("secondary-k", cx))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.on_toggle_actions(&ToggleActions, window, cx);
                                    this.input.update(cx, |input, cx| input.focus(window, cx));
                                })),
                        )
                    }),
            )
    }

    fn render_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let selected = self.panel?;
        let item = self.selected_item()?;
        let theme = cx.theme().clone();
        let entries = actions_for(item);
        Some(
            v_flex()
                .id("palette-actions-panel")
                .test_support()
                .role(gpui_kit::Role::Menu)
                .aria_label(SharedString::from(format!("Actions for {}", item.label)))
                .absolute()
                .right(rems(0.5333))
                .bottom(rems(2.9333))
                // 300px, as drawn.
                .w(rems(20.))
                .p(rems(0.2667))
                .rounded(theme.radius_lg)
                .bg(theme.popover)
                .border_1()
                .border_color(theme.border)
                .shadow_md()
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .px(rems(0.5333))
                        .py(rems(0.4))
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .when(item.mono, |d| d.font_family(theme.mono_font_family.clone()))
                        .child(item.label.clone()),
                )
                .children(entries.into_iter().enumerate().flat_map(|(ix, e)| {
                    let action = e.action;
                    // A divider sets the entry apart from those before, as drawn.
                    let divider = e.separated.then(|| div().h_px().my(rems(0.2667)).bg(theme.border).into_any_element());
                    let row = h_flex()
                        .id(ElementId::Name(format!("palette-action-{}", e.label).into()))
                        .test_support()
                        .role(gpui_kit::Role::MenuItem)
                        .aria_label(e.label.clone())
                        .h(rems(1.8667))
                        .px(rems(0.5333))
                        .gap(rems(0.5333))
                        .rounded(theme.radius)
                        .text_sm()
                        .text_color(theme.foreground)
                        .when(ix == selected, |this| this.bg(jnana_ui::tokens::primary_tint(cx)))
                        .when(ix != selected, |this| this.hover(|s| s.bg(theme.list_hover)))
                        .on_click(cx.listener(move |this, _, window, cx| this.run(action, window, cx)))
                        .child(Icon::new(e.icon).small().text_color(theme.muted_foreground))
                        .child(div().flex_1().child(e.label.clone()))
                        .children(e.key.map(|k| keycap_for(k, cx)))
                        .into_any_element();
                    divider.into_iter().chain([row])
                }))
                .into_any_element(),
        )
    }
}

impl Render for PaletteView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.first_render {
            self.first_render = false;
            self.input.update(cx, |input, cx| input.focus(window, cx));
        }
        let theme = cx.theme().clone();
        // Recent queries are highlighted a few per frame, top rows first;
        // the rest show plain until a later frame (board 7.11).
        self.hl.start(HL_PER_FRAME);
        let rows = self.render_rows(window, cx);
        let empty = rows.is_empty();
        let preview = if empty { None } else { self.render_preview(window, cx) };
        if self.hl.pending() {
            if sql_hl::ready() {
                window.request_animation_frame();
            } else {
                // Making the shared highlighter takes tens of ms, once per
                // run: after this frame, so the palette shows first.
                cx.on_next_frame(window, |_, _, cx| {
                    sql_hl::warm();
                    cx.notify();
                });
            }
        }
        let has_preview = preview.is_some();
        let strip = (self.scope == Scope::Connections).then(|| self.render_strip(cx));
        let list = div()
            .id("palette-results")
            .test_support()
            .role(gpui_kit::Role::ListBox)
            .aria_label(SharedString::from("Results"))
            .flex()
            .flex_col()
            .h_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .px(rems(0.4))
            .pb(rems(0.4))
            // 600px beside the preview, as drawn.
            .map(|this| if has_preview { this.w(rems(40.)).flex_none() } else { this.flex_1().min_w_0() })
            .children(strip)
            .when(empty, |this| this.child(self.render_empty(cx)))
            .children(rows);
        v_flex()
            .id("command")
            .test_support()
            .key_context(CONTEXT)
            .on_action(cx.listener(Self::on_select_prev))
            .on_action(cx.listener(Self::on_select_next))
            .on_action(cx.listener(Self::on_confirm))
            .on_action(cx.listener(Self::on_confirm_secondary))
            .on_action(cx.listener(Self::on_next_scope))
            .on_action(cx.listener(Self::on_prev_scope))
            .on_action(cx.listener(Self::on_remove_scope))
            .on_action(cx.listener(Self::on_toggle_actions))
            .on_action(cx.listener(Self::on_close_actions))
            .on_action(cx.listener(Self::on_copy_row))
            .on_action(cx.listener(Self::on_scan_again))
            .on_action(cx.listener(Self::on_new_connection_here))
            // ⌘Y with the palette open: its own Recent queries scope, not a
            // second palette.
            .on_action(cx.listener(|this, _: &jnana_ui::actions::ShowHistory, window, cx| {
                if this.scope != Scope::Queries {
                    this.input.update(cx, |input, cx| input.set_value("", window, cx));
                    this.set_scope(Scope::Queries, window, cx);
                }
            }))
            .relative()
            .w_full()
            // 588px, as drawn.
            .h(rems(39.2))
            .overflow_hidden()
            .bg(theme.popover)
            .text_sm()
            .text_color(theme.foreground)
            .child(self.render_input_row(cx))
            .child(self.render_scopes(cx))
            .child(h_flex().flex_1().min_h_0().items_start().child(list).children(preview))
            .child(self.render_footer(cx))
            .children(self.render_panel(cx))
    }
}

// ----------------------------------------------------------------------
// Helpers
// ----------------------------------------------------------------------

/// The preview's SQL box: as tall as its lines, shrinking to the room the
/// pane leaves between its header and facts, then scrolling (wheel over it,
/// the kit's scrollbar); ↑↓ stay with the list, whose box has the focus.
fn sql_box(lines: gpui_kit::Div, scroll: &ScrollHandle, theme: &gpui_kit::component::Theme) -> gpui_kit::Div {
    v_flex()
        .relative()
        .flex_shrink_1()
        .min_h_0()
        .mx(rems(1.0667))
        .mt(rems(0.8))
        .rounded(theme.radius)
        .overflow_hidden()
        .bg(theme.background)
        .border_1()
        .border_color(theme.border)
        .child(
            div()
                .id("palette-preview-sql")
                .test_support()
                .flex_shrink_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(scroll)
                .px(rems(0.8))
                .py(rems(0.5333))
                .child(lines),
        )
        .vertical_scrollbar(scroll)
}

/// Whether `item`'s preview text is SQL, to show in the editor's colours:
/// query tabs (table tabs too: their editor holds the table's script),
/// scratch files and `.sql` files. Recent queries have their own path.
fn previews_sql(item: &Item) -> bool {
    match &item.target {
        Target::Tab { .. } => item.kind == Kind::QueryTab,
        Target::File { path, .. } => item.kind == Kind::Scratch || path.extension().is_some_and(|e| e.eq_ignore_ascii_case("sql")),
        _ => false,
    }
}

/// How long after the pick the landing is checked: the palette's exit
/// transition, plus a frame.
pub fn landing_check_delay() -> Duration {
    *gpui_kit::component::dialog::ANIMATION_DURATION + Duration::from_millis(50)
}

/// Keeps the keyboard where a pick landed (the tab it brought to the
/// front, its editor, a history tab) through the palette's exit: once the
/// dialog has left, focus that is gone, or that went back to what had it
/// before the palette, returns to the landing. A pick that moved no focus
/// (Copy) is left alone, and so is focus the user moved elsewhere since.
fn keep_landing_focus(restored: Option<FocusHandle>, window: &mut Window, cx: &mut App) {
    let Some(landed) = window.focused(cx) else { return };
    if restored.as_ref() == Some(&landed) {
        return;
    }
    let landed = landed.downgrade();
    let restored = restored.map(|h| h.downgrade());
    window
        .spawn(cx, async move |cx| {
            cx.background_executor().timer(landing_check_delay()).await;
            _ = cx.update(|window, cx| {
                let Some(landed) = landed.upgrade() else { return };
                let now = window.focused(cx);
                let stale = match (&now, restored.and_then(|r| r.upgrade())) {
                    (None, _) => true,
                    (Some(now), Some(before)) => *now == before,
                    (Some(_), None) => false,
                };
                if stale && now.as_ref() != Some(&landed) {
                    landed.focus(window, cx);
                }
            });
        })
        .detach();
}

/// "nfs-prod or shop", "a, b or c".
fn join_or(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} or {last}", rest.join(", ")),
    }
}


fn env_color(env: Environment, theme: &gpui_kit::component::Theme) -> Hsla {
    match env {
        Environment::Production => theme.danger,
        Environment::Staging => theme.warning,
        Environment::Development | Environment::Local => theme.muted_foreground,
    }
}

/// The environment dot (7px, as drawn).
fn env_dot(color: Hsla, _theme: &gpui_kit::component::Theme) -> impl IntoElement {
    div().flex_none().size(rems(0.4667)).rounded_full().bg(color)
}

/// The dot after a table that is open in a tab (6px, as drawn).
fn open_dot(theme: &gpui_kit::component::Theme) -> impl IntoElement {
    div()
        .id("palette-open-dot")
        .test_support()
        .aria_label(SharedString::from("Open in a tab"))
        .flex_none()
        .size(rems(0.4))
        .rounded_full()
        .bg(theme.primary)
}

/// One keycap for a chord GPUI parses (`secondary-enter` is ⌘↵ on macOS,
/// Ctrl+Enter elsewhere).
fn keycap_for(keystroke: &'static str, cx: &App) -> AnyElement {
    // `Keystroke::parse` keeps `secondary` as a key name; bindings resolve
    // it per platform, so the keycap does too.
    let (secondary, rest) = match keystroke.strip_prefix("secondary-") {
        Some(rest) => (true, rest),
        None => (false, keystroke),
    };
    match Keystroke::parse(rest) {
        Ok(mut k) => {
            if secondary {
                if cfg!(target_os = "macos") {
                    k.modifiers.platform = true;
                } else {
                    k.modifiers.control = true;
                }
            }
            Kbd::new(k).outline().into_any_element()
        }
        Err(_) => keycap(keystroke, cx),
    }
}

/// One keycap with literal text (`↑↓`, a prefix), drawn like the kit's
/// outline `Kbd`.
fn keycap(text: impl Into<SharedString>, cx: &App) -> AnyElement {
    let theme = cx.theme();
    div()
        .flex_none()
        .px_1()
        .py_0p5()
        .rounded(theme.radius * 0.5)
        .border_1()
        .border_color(theme.border)
        .bg(theme.background)
        .text_xs()
        .text_color(theme.muted_foreground)
        .font_family(theme.mono_font_family.clone())
        .line_height(gpui_kit::relative(1.))
        .child(text.into())
        .into_any_element()
}

/// An action's shortcut keycap, if it is bound.
fn shortcut(command: &PaletteCommand, window: &Window) -> Option<AnyElement> {
    let action = command.action.as_ref()?;
    // Run commands are bound in the query tab's context.
    Kbd::binding_for_action(action.as_ref(), command.context, window)
        .or_else(|| Kbd::binding_for_action(action.as_ref(), None, window))
        .or_else(|| Kbd::binding_for_action(action.as_ref(), Some(QUERY_CONTEXT), window))
        .map(|k| k.outline().into_any_element())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_and_names_read_as_drawn() {
        assert_eq!(join_or(&["nfs-prod".into(), "shop".into()]), "nfs-prod or shop");
        assert_eq!(join_or(&["a".into(), "b".into(), "c".into()]), "a, b or c");
    }

    #[test]
    fn sql_previews_are_tabs_scratch_and_sql_files() {
        use crate::palette::index::tests::item;
        let connection = Uuid::nil();
        let with = |kind: Kind, target: Target| {
            let mut i = item(kind, "x");
            i.target = target;
            i
        };
        let file = |name: &str| Target::File { path: PathBuf::from("reports").join(name), connection };
        assert!(previews_sql(&with(Kind::File, file("a.sql"))));
        assert!(previews_sql(&with(Kind::File, file("A.SQL"))), "any case");
        assert!(!previews_sql(&with(Kind::File, file("notes.txt"))), "other files stay plain");
        assert!(previews_sql(&with(Kind::Scratch, file("shop"))), "scratch, whatever its name");
        let tab = || Target::Tab { id: EntityId::from(1u64), connection };
        assert!(previews_sql(&with(Kind::QueryTab, tab())), "query and table tabs");
        assert!(!previews_sql(&with(Kind::ConnTab, tab())), "a connection tab has no SQL");
        assert!(!previews_sql(&with(Kind::Table, Target::Connection(connection))));
    }

    /// A pane of the preview's height holding a 150-line statement's box.
    struct LongPreview(ScrollHandle);

    impl Render for LongPreview {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let lines = v_flex().children((0..150).map(|i| {
                div().debug_selector(move || format!("preview-line-{i}")).child(format!("  , column_{i}"))
            }));
            v_flex().size_full().child(sql_box(lines, &self.0, &cx.theme().clone()))
        }
    }

    #[gpui_kit::test]
    fn a_long_preview_scrolls_inside_the_pane(cx: &mut gpui_kit::TestAppContext) {
        cx.update(gpui_kit::init);
        let scroll = ScrollHandle::new();
        let (_, cx) = cx.add_window_view({
            let scroll = scroll.clone();
            move |_, _| LongPreview(scroll)
        });
        let draw = |cx: &mut gpui_kit::VisualTestContext| cx.update(|window, cx| window.draw(cx).clear(cx));
        draw(cx);
        assert!(scroll.max_offset().y > gpui_kit::px(0.), "150 lines overflow the pane, so the box scrolls");
        let viewport = scroll.bounds();
        let late = cx.debug_bounds("preview-line-149").expect("the last line is laid out");
        assert!(late.top() > viewport.bottom(), "before scrolling the last line is below the box");

        // Scrolled to the end (as the wheel or the scrollbar would), the
        // last line shows inside the box.
        scroll.set_offset(gpui_kit::point(gpui_kit::px(0.), -scroll.max_offset().y));
        draw(cx);
        let late = cx.debug_bounds("preview-line-149").expect("the last line is laid out");
        let viewport = scroll.bounds();
        assert!(
            late.top() >= viewport.top() && late.bottom() <= viewport.bottom() + gpui_kit::px(1.),
            "the last line is inside the box: {late:?} in {viewport:?}"
        );
    }
}

/// The selection key of a group's header row.
fn folder_key(path: &str) -> String {
    format!("folder:{path}")
}
