//! The Connections page (phase 11f, boards `ConnPage` and `ConnPageManage`):
//! first in the side panel, above Database; ⌘⇧O shows it. It lists every
//! connection Jnana has: Open (those with a tab, in tab order, with how many
//! tabs each has), then all of them by the user's groups, the open ones
//! marked with a dot. Enter or a click switches to a connection's tab, or
//! connects in a new one (the shell does that: never a second tab).
//!
//! The look is board `connections-rows`: every mark in a 1 rem column (the
//! engine at the left; the live dot, a warning or a group's fold chevron in
//! the right-edge column), groups as `GroupRow`s with their members one level
//! in, and the connections in no group last under "No group".
//!
//! Rows are quiet: they say nothing about sign-in when it works, only a
//! refused password, a missing one or a host that can't be reached. Found
//! and imported connections are plain connections here: where one came from
//! is never shown (board `ConnNoSource`).
//!
//! Managing: drag a row onto a group's header (or a row in it) to move it
//! there; F2 renames the selection in place; Delete asks first; ← → fold.
//! Groups, folding and the profiles live in [`ProfileStore`]; the shell hosts
//! the page and answers [`ConnectionsPageEvent`].

use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, Theme, h_flex, v_flex,
    button::Button,
    input::{Input, InputEvent, InputState},
    menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem},
    tooltip::Tooltip,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, ClickEvent, ClipboardItem, Context, ElementId, Entity, EventEmitter,
    FocusHandle, Focusable, FontWeight, Hsla, InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent,
    ParentElement as _, Render, Role, ScrollHandle, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, actions, div, prelude::FluentBuilder as _, rems,
};
use gpui_kit::base::TestSupportExt as _;
use jnana_connections::{
    ConnStatus, ConnectionRegistry, Discovery, Mode, ProfileStore, SignIn, group_label, normalize_group,
    open_connection_dialog,
};
use jnana_db::{ConnectionProfile, EngineMark, Environment};
use jnana_ui::system::{GroupRow, IconButton, ListRow, MarkColumn, MenuRow, ObjectMark, SectionHeader};
use jnana_ui::{AppIcon, ItemAnchor, PanelBar, PanelFilter, StatusDot, Tone, actions::{FocusPanelFilter, OpenContextMenu, key_binding}};
use uuid::Uuid;

actions!(
    connections_page,
    [
        /// Select the row above.
        SelectPrev,
        /// Select the row below.
        SelectNext,
        /// Fold the selected group (or the group of the selected row).
        Fold,
        /// Unfold the selected group.
        Unfold,
        /// Switch to the selected connection's tab, or connect in a new one;
        /// on a group, fold or unfold it.
        OpenSelected,
        /// Edit connection… on the selected connection.
        EditSelected,
        /// Rename the selected connection or group in place.
        RenameSelected,
        /// Delete the selected connection or group, asking first.
        DeleteSelected,
        /// Cancel a rename.
        CancelRename,
    ]
);

/// Key context of the page's list (F2 and Delete act only here).
pub const PAGE_CONTEXT: &str = "ConnectionsPage";

/// Binds the page's keys. Called from [`crate::init`].
pub(crate) fn bind_keys(cx: &mut App) {
    let context = Some(PAGE_CONTEXT);
    let bindings = [
        key_binding("up", Box::new(SelectPrev), context, cx),
        key_binding("down", Box::new(SelectNext), context, cx),
        key_binding("left", Box::new(Fold), context, cx),
        key_binding("right", Box::new(Unfold), context, cx),
        key_binding("enter", Box::new(OpenSelected), context, cx),
        key_binding("secondary-enter", Box::new(EditSelected), context, cx),
        key_binding("f2", Box::new(RenameSelected), context, cx),
        key_binding("delete", Box::new(DeleteSelected), context, cx),
        key_binding("secondary-backspace", Box::new(DeleteSelected), context, cx),
        key_binding("escape", Box::new(CancelRename), context, cx),
    ];
    cx.bind_keys(bindings);
}

/// A connection with a tab open in the window, as the shell lists them (in
/// tab order).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpenConnection {
    pub id: Uuid,
    /// Tabs on it (its connection tab and the query tabs, terminals in it).
    pub tabs: usize,
    /// It is the connection tab in front ("this tab").
    pub current: bool,
}

/// What the page asks the shell for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectionsPageEvent {
    /// Switch to its tab when it has one, else connect in a new tab.
    Open(Uuid),
    /// A new query tab on it.
    NewQueryTab(Uuid),
    /// A new terminal on it.
    NewTerminal(Uuid),
    /// End its session and keep its tabs (the shell asks about open
    /// transactions).
    EndSession(Uuid),
    /// Close connection: its tabs close and are remembered (the shell asks
    /// when something would be lost or stop).
    Close(Uuid),
    /// "Merge with {other}…" (phase 15f): the merge sheet for `id` and its
    /// twin `other`; the sheet decides which copy is kept.
    MergeWith { id: Uuid, other: Uuid },
    /// "Undo merge" on the kept connection, after the toast is gone.
    UndoMerge { kept: Uuid },
}

// ---------------------------------------------------------------------------
// The list, as data
// ---------------------------------------------------------------------------

/// The one thing a row says about sign-in: only what needs you.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Warning {
    Refused,
    NoPassword,
    /// The server didn't answer (the reachability check, a failed connect
    /// or the scan's sign-in try).
    NotAnswering,
    /// Connecting failed for another reason (TLS, SSH, a server error).
    Failed,
}

impl Warning {
    /// The mark a row shows in its status slot.
    fn mark(self) -> &'static str {
        match self {
            Warning::Refused | Warning::Failed => "✕",
            Warning::NoPassword | Warning::NotAnswering => "!",
        }
    }

    /// The mark's tooltip.
    fn words(self) -> &'static str {
        match self {
            Warning::Refused => "Password refused",
            Warning::NoPassword => "Needs a password",
            Warning::NotAnswering => "Not answering",
            Warning::Failed => "Couldn’t connect",
        }
    }

    fn color(self, theme: &Theme) -> Hsla {
        match self {
            Warning::Refused | Warning::Failed => theme.danger,
            Warning::NoPassword | Warning::NotAnswering => theme.warning,
        }
    }
}

/// The warning for a connect that failed (QA 11e: an open connection whose
/// connect failed shows it too, not the green dot).
pub(crate) fn warning_of_failure(error: &str) -> Warning {
    match crate::failure::trouble_of(error) {
        crate::failure::Trouble::NotAnswering => Warning::NotAnswering,
        crate::failure::Trouble::PasswordRefused => Warning::Refused,
        crate::failure::Trouble::Other => Warning::Failed,
    }
}

/// The warning for a sign-in result (none when it works or wasn't tried).
pub(crate) fn warning_of(sign_in: &SignIn) -> Option<Warning> {
    match sign_in {
        SignIn::Refused { .. } => Some(Warning::Refused),
        SignIn::NoPassword => Some(Warning::NoPassword),
        SignIn::Unreachable { .. } => Some(Warning::NotAnswering),
        _ => None,
    }
}

/// What the list needs of a profile.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Facts {
    pub id: Uuid,
    pub name: String,
    pub group: Option<String>,
    pub host: String,
    pub database: String,
}

impl Facts {
    fn of(p: &ConnectionProfile) -> Self {
        Facts {
            id: p.id,
            name: p.display_name(),
            group: p.group.clone(),
            host: p.host.clone(),
            database: p.database.clone(),
        }
    }

    /// The filter matches names, groups, hosts and databases.
    fn matches(&self, query: &str) -> bool {
        let has = |s: &str| s.to_lowercase().contains(query);
        has(&self.name) || has(&self.host) || has(&self.database) || self.group.as_deref().is_some_and(|g| group_matches(g, query))
    }
}

fn group_matches(path: &str, query: &str) -> bool {
    path.to_lowercase().contains(query) || group_label(path).to_lowercase().contains(query)
}

/// One line of the page's list.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Line {
    /// "Open", with every open connection's tabs counted.
    OpenHeader { tabs: usize },
    Open { id: Uuid, tabs: usize, current: bool },
    /// "All connections", "12 in 3 groups".
    AllHeader { connections: usize, groups: usize },
    /// A group's header; `count` the connections shown in it.
    Group { path: String, count: usize, folded: bool },
    /// An empty group: "Empty. Drag connections here."
    Empty { path: String },
    /// "No group": heads the connections in no group, when groups come before them.
    LooseHeader,
    /// A connection under its group (`group`), or at the top level.
    Conn { id: Uuid, group: Option<String> },
    /// The filter matched nothing.
    NoMatch,
}

/// What can be selected: a connection under Open, one in the list, or a
/// group.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Sel {
    Open(Uuid),
    Conn(Uuid),
    Group(String),
}

impl Line {
    pub(crate) fn sel(&self) -> Option<Sel> {
        match self {
            Line::Open { id, .. } => Some(Sel::Open(*id)),
            Line::Conn { id, .. } => Some(Sel::Conn(*id)),
            Line::Group { path, .. } => Some(Sel::Group(path.clone())),
            _ => None,
        }
    }
}

/// The page's lines: Open in tab order, then every group in the order it was
/// made (an empty one says so), then the connections in no group. While
/// filtering (`query`, any case) only what matches is listed, a group whose
/// name matches with all of its connections, and folded groups open.
pub(crate) fn lines(
    profiles: &[Facts],
    groups: &[String],
    open: &[OpenConnection],
    folded: &dyn Fn(&str) -> bool,
    query: &str,
) -> Vec<Line> {
    let query = query.trim().to_lowercase();
    let filtering = !query.is_empty();
    let name_of = |id: Uuid| profiles.iter().find(|p| p.id == id);
    let mut out = Vec::new();

    let open: Vec<&OpenConnection> =
        open.iter().filter(|o| name_of(o.id).is_some_and(|p| !filtering || p.matches(&query))).collect();
    if !open.is_empty() {
        out.push(Line::OpenHeader { tabs: open.iter().map(|o| o.tabs).sum() });
        out.extend(open.iter().map(|o| Line::Open { id: o.id, tabs: o.tabs, current: o.current }));
    }

    let mut body = Vec::new();
    let mut shown_groups = 0;
    for path in groups {
        let members: Vec<&Facts> = profiles.iter().filter(|p| p.group.as_deref() == Some(path.as_str())).collect();
        let whole = filtering && group_matches(path, &query);
        let members: Vec<&Facts> = if filtering && !whole { members.into_iter().filter(|p| p.matches(&query)).collect() } else { members };
        if filtering && !whole && members.is_empty() {
            continue;
        }
        shown_groups += 1;
        let is_folded = !filtering && folded(path);
        body.push(Line::Group { path: path.clone(), count: members.len(), folded: is_folded });
        if is_folded {
            continue;
        }
        if members.is_empty() {
            body.push(Line::Empty { path: path.clone() });
        }
        body.extend(members.iter().map(|p| Line::Conn { id: p.id, group: Some(path.clone()) }));
    }
    // In no group, or in one the list doesn't know.
    let loose: Vec<&Facts> = profiles
        .iter()
        .filter(|p| p.group.as_ref().is_none_or(|g| !groups.contains(g)))
        .filter(|p| !filtering || p.matches(&query))
        .collect();
    // Board "connections-rows": under groups they are headed "No group".
    if shown_groups > 0 && !loose.is_empty() {
        body.push(Line::LooseHeader);
    }
    body.extend(loose.into_iter().map(|p| Line::Conn { id: p.id, group: None }));

    if filtering && out.is_empty() && body.is_empty() {
        return vec![Line::NoMatch];
    }
    let connections = if filtering { body.iter().filter(|l| matches!(l, Line::Conn { .. })).count() } else { profiles.len() };
    out.push(Line::AllHeader { connections, groups: if filtering { shown_groups } else { groups.len() } });
    out.extend(body);
    out
}

/// How many groups a group path is inside: "prod/finance" is one level in.
fn group_depth(path: &str) -> u8 {
    path.matches('/').count().min(u8::MAX as usize) as u8
}

/// A group's own name on its line: the last segment of its path ("finance"
/// for "prod/finance"; its whole path is in its label).
fn group_name(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_string()
}

/// "12 in 3 groups", "4" with no groups.
pub(crate) fn all_meta(connections: usize, groups: usize) -> String {
    match groups {
        0 => connections.to_string(),
        1 => format!("{connections} in 1 group"),
        n => format!("{connections} in {n} groups"),
    }
}

/// "1 tab", "4 tabs".
pub(crate) fn tabs_text(tabs: usize) -> String {
    if tabs == 1 { "1 tab".into() } else { format!("{tabs} tabs") }
}

/// The footer: when Jnana last looked for databases on this computer.
pub(crate) fn footer_text(running: bool, done: usize, total: usize, scanned: bool, finished_ago: Option<u64>) -> String {
    if running {
        return format!("Looking for databases on this computer: {done} of {total} places.");
    }
    match finished_ago {
        Some(secs) => format!("Looked for databases on this computer {}.", ago(secs)),
        None if scanned => "Looked for databases on this computer.".into(),
        None => "Jnana hasn’t looked for databases on this computer yet.".into(),
    }
}

/// "just now", "2 min ago", "3 h ago", "yesterday", "4 days ago".
pub(crate) fn ago(secs: u64) -> String {
    match secs {
        0..60 => "just now".into(),
        60..3_600 => format!("{} min ago", secs / 60),
        3_600..86_400 => format!("{} h ago", secs / 3_600),
        86_400..172_800 => "yesterday".into(),
        _ => format!("{} days ago", secs / 86_400),
    }
}

/// The name a new group gets: "New group", then "New group 2"…, inside
/// `parent` when given.
pub(crate) fn new_group_name(groups: &[String], parent: Option<&str>) -> String {
    let path = |n: usize| {
        let leaf = if n == 1 { "New group".to_string() } else { format!("New group {n}") };
        match parent {
            Some(p) => format!("{p}/{leaf}"),
            None => leaf,
        }
    };
    (1..).map(path).find(|p| !groups.contains(p)).unwrap_or_default()
}

/// The new path of group `path` renamed to `typed` ("prod / live" → "prod/live").
pub(crate) fn renamed_path(typed: &str) -> Option<String> {
    normalize_group(typed)
}

// ---------------------------------------------------------------------------
// The page
// ---------------------------------------------------------------------------

/// What is being renamed in place.
#[derive(Clone, Debug, PartialEq)]
enum Renaming {
    Conn(Uuid),
    Group(String),
}

/// A connection being dragged.
#[derive(Clone)]
struct Dragged {
    id: Uuid,
    name: SharedString,
    mark: EngineMark,
}

/// The ghost under the pointer while dragging.
struct DragGhost(Dragged);

impl Render for DragGhost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        h_flex()
            .gap_1p5()
            .px_2()
            .py_1()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .shadow_md()
            .text_sm()
            .text_color(theme.popover_foreground)
            .child(ObjectMark::engine(self.0.mark))
            .child(self.0.name.clone())
    }
}

pub struct ConnectionsPage {
    focus: FocusHandle,
    filter: Entity<InputState>,
    /// The PanelBar's filter: shown after Filter or ⌘F, and while it holds
    /// text (phase 21b).
    panel_filter: Entity<PanelFilter>,
    open: Vec<OpenConnection>,
    /// The start view is beside it: that page says when Jnana looked.
    beside_start: bool,
    narrow: bool,
    selected: Option<Sel>,
    renaming: Option<(Renaming, Entity<InputState>)>,
    /// The row whose menu was opened last: its tooltip stays off.
    menu_row: Option<Uuid>,
    /// Where the selected row is, for ⇧F10.
    menu_anchor: ItemAnchor,
    scroll: ScrollHandle,
    /// The shell changed what the panel shows while it was drawing the
    /// window, so a kept drawing of the panel is out of date.
    stale: bool,
    _subscriptions: Vec<Subscription>,
    _rename_subscription: Option<Subscription>,
}

impl EventEmitter<ConnectionsPageEvent> for ConnectionsPage {}

#[cfg(any(test, feature = "test-support"))]
std::thread_local! {
    static PANEL_DRAWS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many times a Connections panel has been built on this thread: tests
/// pin by count that typing elsewhere builds none.
#[doc(hidden)]
#[cfg(any(test, feature = "test-support"))]
pub fn panel_draws() -> u64 {
    PANEL_DRAWS.with(std::cell::Cell::get)
}

impl Focusable for ConnectionsPage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ConnectionsPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter connections and groups"));
        let mut subscriptions = vec![
            cx.subscribe(&ProfileStore::global(cx), |_, _, _: &jnana_connections::ProfileEvent, cx| cx.notify()),
            cx.observe(&ConnectionRegistry::global(cx), |_, _, cx| cx.notify()),
            cx.observe(&jnana_connections::SshAsks::global(cx), |_, _, cx| cx.notify()),
            cx.subscribe_in(&filter, window, |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    this.keep_selection_shown(cx);
                    cx.notify();
                }
                // From the filter: ↵ opens the selected row, ⌘↵ edits it.
                InputEvent::PressEnter { secondary: true, .. } => this.on_edit_selected(&EditSelected, window, cx),
                InputEvent::PressEnter { .. } => this.open_selected(cx),
                _ => {}
            }),
        ];
        if let Some(discovery) = Discovery::try_global(cx) {
            subscriptions.push(cx.observe(&discovery, |_, _, cx| cx.notify()));
        }
        let focus = cx.focus_handle();
        // Esc in the field folds it and gives focus back to the list.
        let panel_filter = cx.new(|cx| {
            let mut f = PanelFilter::new(filter.clone(), window, cx);
            f.return_focus_to(focus.clone());
            f
        });
        subscriptions.push(cx.observe(&panel_filter, |_, _, cx| cx.notify()));
        Self {
            focus,
            filter,
            panel_filter,
            open: Vec::new(),
            beside_start: false,
            narrow: false,
            selected: None,
            renaming: None,
            menu_row: None,
            menu_anchor: ItemAnchor::default(),
            scroll: ScrollHandle::new(),
            stale: false,
            _subscriptions: subscriptions,
            _rename_subscription: None,
        }
    }

    /// The connections with a tab open, in tab order (the shell calls this
    /// whenever its tabs change).
    pub fn set_open(&mut self, open: Vec<OpenConnection>, cx: &mut Context<Self>) {
        if open != self.open {
            self.open = open;
            self.stale = true;
            cx.notify();
        }
    }

    /// Whether the panel is narrow (the shell says): its rows shorten the
    /// environment's word and leave out the tab count, for the name.
    pub fn set_narrow(&mut self, narrow: bool, cx: &mut Context<Self>) {
        if self.narrow != narrow {
            self.narrow = narrow;
            self.stale = true;
            cx.notify();
        }
    }

    /// Whether the start view is beside the panel (the shell says).
    pub fn beside_start_page(&mut self, beside: bool, cx: &mut Context<Self>) {
        if self.beside_start != beside {
            self.beside_start = beside;
            self.stale = true;
            cx.notify();
        }
    }

    /// Whether the shell changed the panel since it last asked. A notify made
    /// during a draw reaches no kept drawing, so the shell draws it anew.
    pub fn take_stale(&mut self) -> bool {
        std::mem::take(&mut self.stale)
    }

    /// A click on the rail: read everything again.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        cx.notify();
    }

    fn lines(&self, cx: &App) -> Vec<Line> {
        let store = ProfileStore::global(cx);
        let store = store.read(cx);
        let facts: Vec<Facts> = store.profiles().iter().map(Facts::of).collect();
        let groups: Vec<String> = store.groups().into_iter().map(|(g, _)| g).collect();
        let query = self.filter.read(cx).value();
        lines(&facts, &groups, &self.open, &|g| store.is_folded(g), &query)
    }

    fn selectable(&self, cx: &App) -> Vec<Sel> {
        self.lines(cx).iter().filter_map(Line::sel).collect()
    }

    /// The selected row stays selected only while it is listed.
    fn keep_selection_shown(&mut self, cx: &App) {
        if let Some(sel) = &self.selected
            && !self.selectable(cx).contains(sel)
        {
            self.selected = None;
        }
    }

    fn select(&mut self, sel: Sel, cx: &mut Context<Self>) {
        self.menu_row = None;
        let lines = self.lines(cx);
        if let Some(ix) = lines.iter().position(|l| l.sel().as_ref() == Some(&sel)) {
            self.scroll.scroll_to_item(ix);
        }
        self.selected = Some(sel);
        cx.notify();
    }

    fn move_selection(&mut self, down: bool, cx: &mut Context<Self>) {
        let all = self.selectable(cx);
        if all.is_empty() {
            return;
        }
        let at = self.selected.as_ref().and_then(|s| all.iter().position(|a| a == s));
        let next = match (at, down) {
            (None, true) => 0,
            (None, false) => all.len() - 1,
            (Some(i), true) => (i + 1).min(all.len() - 1),
            (Some(i), false) => i.saturating_sub(1),
        };
        self.select(all[next].clone(), cx);
    }

    fn selected_id(&self) -> Option<Uuid> {
        match &self.selected {
            Some(Sel::Open(id) | Sel::Conn(id)) => Some(*id),
            _ => None,
        }
    }

    /// The group the selection is or is in.
    fn selected_group(&self, cx: &App) -> Option<String> {
        match &self.selected {
            Some(Sel::Group(path)) => Some(path.clone()),
            Some(Sel::Conn(id)) => ProfileStore::global(cx).read(cx).profile(*id).and_then(|p| p.group.clone()),
            _ => None,
        }
    }

    fn is_open(&self, id: Uuid) -> bool {
        self.open.iter().any(|o| o.id == id)
    }

    fn open_connection(&mut self, id: Uuid, cx: &mut Context<Self>) {
        cx.emit(ConnectionsPageEvent::Open(id));
    }

    fn set_folded(&mut self, path: &str, folded: bool, cx: &mut Context<Self>) {
        ProfileStore::global(cx).update(cx, |s, cx| s.set_folded(path, folded, cx));
    }

    fn fold_all(&mut self, cx: &mut Context<Self>) {
        let store = ProfileStore::global(cx);
        let groups: Vec<String> = store.read(cx).groups().into_iter().map(|(g, _)| g).collect();
        store.update(cx, |s, cx| {
            for g in &groups {
                s.set_folded(g, true, cx);
            }
        });
    }

    fn on_select_prev(&mut self, _: &SelectPrev, _: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(false, cx);
    }

    fn on_select_next(&mut self, _: &SelectNext, _: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(true, cx);
    }

    /// ←: fold the selected group; on a row in a group, fold its group and
    /// select the group.
    fn on_fold(&mut self, _: &Fold, _: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.selected_group(cx) else { return };
        self.set_folded(&path, true, cx);
        self.select(Sel::Group(path), cx);
    }

    fn on_unfold(&mut self, _: &Unfold, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(Sel::Group(path)) = self.selected.clone() {
            self.set_folded(&path, false, cx);
        }
    }

    fn on_open_selected(&mut self, _: &OpenSelected, window: &mut Window, cx: &mut Context<Self>) {
        // Enter on a control inside the list (a row's ✕) is that control's.
        if !self.focus.is_focused(window) {
            cx.propagate();
            return;
        }
        self.open_selected(cx);
    }

    /// Opens the selected connection, or folds the selected group.
    fn open_selected(&mut self, cx: &mut Context<Self>) {
        match self.selected.clone() {
            Some(Sel::Open(id) | Sel::Conn(id)) => self.open_connection(id, cx),
            Some(Sel::Group(path)) => {
                let folded = ProfileStore::global(cx).read(cx).is_folded(&path);
                self.set_folded(&path, !folded, cx);
            }
            None => {}
        }
    }

    fn on_edit_selected(&mut self, _: &EditSelected, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.selected_id() {
            open_connection_dialog(Mode::Edit(id, None), window, cx);
        }
    }

    fn on_rename_selected(&mut self, _: &RenameSelected, window: &mut Window, cx: &mut Context<Self>) {
        match self.selected.clone() {
            Some(Sel::Open(id) | Sel::Conn(id)) => self.start_rename(Renaming::Conn(id), window, cx),
            Some(Sel::Group(path)) => self.start_rename(Renaming::Group(path), window, cx),
            None => {}
        }
    }

    fn on_delete_selected(&mut self, _: &DeleteSelected, window: &mut Window, cx: &mut Context<Self>) {
        match self.selected.clone() {
            Some(Sel::Open(id) | Sel::Conn(id)) => jnana_connections::confirm_delete_connection(id, window, cx),
            Some(Sel::Group(path)) => self.ask_delete_group(path, window, cx),
            None => {}
        }
    }

    fn on_cancel_rename(&mut self, _: &CancelRename, window: &mut Window, cx: &mut Context<Self>) {
        if self.renaming.is_some() {
            self.renaming = None;
            self._rename_subscription = None;
            self.focus.focus(window, cx);
            cx.notify();
        } else {
            cx.propagate();
        }
    }

    // -- Rename ------------------------------------------------------------

    fn start_rename(&mut self, what: Renaming, window: &mut Window, cx: &mut Context<Self>) {
        let value = match &what {
            Renaming::Conn(id) => ProfileStore::global(cx).read(cx).profile(*id).map(|p| p.display_name()),
            Renaming::Group(path) => Some(group_label(path)),
        };
        let Some(value) = value else { return };
        let input = cx.new(|cx| InputState::new(window, cx).default_value(value));
        input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        self._rename_subscription = Some(cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| match event {
            InputEvent::PressEnter { .. } => this.finish_rename(true, window, cx),
            InputEvent::Blur => this.finish_rename(true, window, cx),
            _ => {}
        }));
        self.renaming = Some((what, input));
        cx.notify();
    }

    /// Enter (or leaving the field) saves; Esc doesn't.
    fn finish_rename(&mut self, save: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((what, input)) = self.renaming.take() else { return };
        self._rename_subscription = None;
        let typed = input.read(cx).value().trim().to_string();
        let store = ProfileStore::global(cx);
        if save && !typed.is_empty() {
            match &what {
                Renaming::Conn(id) => {
                    if let Some(mut profile) = store.read(cx).profile(*id).cloned()
                        && profile.display_name() != typed
                    {
                        profile.name = typed;
                        store.update(cx, |s, cx| s.save(profile, cx));
                    }
                }
                Renaming::Group(from) => {
                    if let Some(to) = renamed_path(&typed).filter(|to| to != from) {
                        store.update(cx, |s, cx| s.rename_group(from, &to, cx));
                        if self.selected == Some(Sel::Group(from.clone())) {
                            self.selected = Some(Sel::Group(to));
                        }
                    }
                }
            }
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    // -- Groups ------------------------------------------------------------

    /// New group (inside `parent`): made empty, then named in place.
    fn new_group(&mut self, parent: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let store = ProfileStore::global(cx);
        let groups: Vec<String> = store.read(cx).groups().into_iter().map(|(g, _)| g).collect();
        let name = new_group_name(&groups, parent.as_deref());
        let Some(path) = store.update(cx, |s, cx| s.add_group(&name, cx)) else { return };
        if let Some(parent) = parent {
            store.update(cx, |s, cx| s.set_folded(&parent, false, cx));
        }
        self.filter.update(cx, |f, cx| f.set_value("", window, cx));
        self.select(Sel::Group(path.clone()), cx);
        self.start_rename(Renaming::Group(path), window, cx);
    }

    fn move_to_group(&mut self, id: Uuid, group: Option<String>, cx: &mut Context<Self>) {
        ProfileStore::global(cx).update(cx, |s, cx| s.set_group(id, group, cx));
    }

    /// Delete group: asks whether its connections go too or stay, ungrouped
    /// (the shared prompt; an empty group goes at once).
    fn ask_delete_group(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        let empty = !ProfileStore::global(cx)
            .read(cx)
            .profiles()
            .iter()
            .any(|p| p.group.as_deref().is_some_and(|g| g == path || g.starts_with(&format!("{path}/"))));
        if empty {
            ProfileStore::global(cx).update(cx, |s, cx| s.delete_group(&path, false, cx));
        } else {
            jnana_connections::groups_ui::confirm_delete_group(path, window, cx);
        }
    }

    // -- Rendering ---------------------------------------------------------

    /// The PanelBar (phase 21b): "Connections", then Filter, New
    /// connection, New group, Look for databases. The count is the list's
    /// ("All connections 4"). Ids: connections-page-name, -filter, -field.
    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let tool = |id: &'static str, icon: AppIcon, tip: &'static str| {
            IconButton::in_bar(id, icon, tip)
        };
        PanelBar::new("connections-page", "Connections", &self.panel_filter)
            .filters("connections")
            .action(tool("connections-page-new", AppIcon::Add, "New connection").on_click(|_, window, cx| {
                jnana_connections::open_new_connection_in(None, window, cx);
            }))
            .action(tool("connections-page-new-group", AppIcon::NewGroup, "New group").on_click(cx.listener(
                |this, _, window, cx| this.new_group(None, window, cx),
            )))
            .action(tool("connections-page-look", AppIcon::Refresh, "Look for databases").on_click(|_, _, cx| {
                if let Some(d) = Discovery::try_global(cx) {
                    d.update(cx, |d, cx| d.scan_again(cx));
                }
            }))
    }

    fn render_footer(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let text = match Discovery::try_global(cx) {
            Some(d) => {
                let d = d.read(cx);
                let p = d.progress();
                // As the start view reads it (QA 11e): a scan ran, this run or
                // before, even when its end time isn't kept.
                let scanned = d.has_scanned() || p.done > 0 || p.finished_at.is_some();
                let at = p.finished_at.or_else(|| scanned.then(|| d.checked_at().map(|(t, _)| t)).flatten());
                let ago = at.and_then(|t| t.elapsed().ok()).map(|d| d.as_secs());
                footer_text(p.running, p.done, p.total, scanned, ago)
            }
            None => footer_text(false, 0, 0, false, None),
        };
        div()
            .flex_none()
            .px(rems(0.875))
            .py(rems(0.625))
            .border_t_1()
            .border_color(theme.border)
            .text_xs()
            .text_color(theme.muted_foreground)
            // Beside the start view, the page says when Jnana looked.
            .when(!self.beside_start, |d| d.child(text).child(" "))
            .child(
                div()
                    .id("connections-page-where")
                    .text_color(theme.link)
                    .cursor_pointer()
                    .hover(|s| s.underline())
                    .child("Where Jnana looks…")
                    .on_click(|_, window, cx| jnana_connections::open_where_jnana_looks(window, cx)),
            )
    }

    /// A section header (board "connections-rows"): "Open 3 tabs", "All
    /// connections 12 in 3 groups", "No group", with its words as `words`.
    fn render_section(id: &'static str, label: &'static str, meta: Option<String>, words: String) -> AnyElement {
        let header = SectionHeader::new(id, label);
        let header = match meta {
            Some(meta) => header.meta(meta),
            None => header,
        };
        div().id(SharedString::from(format!("{id}-group"))).test_support().role(Role::Label).aria_label(words).child(header).into_any_element()
    }

    fn render_line(&self, line: &Line, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        match line {
            Line::OpenHeader { tabs } => {
                Self::render_section("connections-page-section-open", "Open", Some(tabs_text(*tabs)), format!("Open connections, {}", tabs_text(*tabs)))
            }
            Line::AllHeader { connections, groups } => {
                // What the list leaves out, or won't keep, is said where it
                // is counted.
                let trouble = jnana_connections::trouble_count(ProfileStore::global(cx).read(cx).trouble(), *connections);
                let meta = trouble.unwrap_or_else(|| all_meta(*connections, *groups));
                Self::render_section("connections-page-section-all", "All connections", Some(meta.clone()), format!("All connections, {meta}"))
            }
            Line::LooseHeader => Self::render_section("connections-page-section-loose", "No group", None, "In no group".to_string()),
            Line::NoMatch => div()
                .px_2()
                .py_2()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(format!("No connections or groups match “{}”", self.filter.read(cx).value().trim()))
                .into_any_element(),
            Line::Empty { path } => self.render_empty(path, &theme, cx),
            Line::Group { path, count, folded } => self.render_group(path, *count, *folded, &theme, cx),
            Line::Open { id, tabs, current } => self.render_conn(*id, Place::Open { tabs: *tabs, current: *current }, &theme, cx),
            Line::Conn { id, group } => self.render_conn(*id, Place::List { grouped: group.is_some(), group: group.clone() }, &theme, cx),
        }
    }

    fn render_empty(&self, path: &str, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let target = path.to_string();
        // On the members' lines, one level in: an empty first mark column,
        // then the words on the text line (board "connections-rows").
        let inset = 0.5 + ListRow::STEP_REMS * f32::from(group_depth(path) + 1);
        div()
            .id(ElementId::Name(format!("connections-page-empty-{path}").into()))
            .test_support()
            .aria_label(format!("{} is empty: drag connections here", group_label(path)))
            .h(rems(1.625))
            .pl(rems(inset))
            .pr(rems(0.5))
            .flex()
            .items_center()
            .gap_1p5()
            .rounded(theme.radius)
            .text_xs()
            .text_color(theme.muted_foreground)
            .drag_over::<Dragged>(|s, _, _, cx| s.bg(cx.theme().drop_target))
            .on_drop(cx.listener(move |this, d: &Dragged, _, cx| this.move_to_group(d.id, Some(target.clone()), cx)))
            .child(MarkColumn::new(div()))
            .child("Empty. Drag connections here.")
            .into_any_element()
    }

    fn render_group(&self, path: &str, count: usize, folded: bool, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let selected = self.selected == Some(Sel::Group(path.to_string()));
        let renaming = match &self.renaming {
            Some((Renaming::Group(p), input)) if p == path => Some(input.clone()),
            _ => None,
        };
        let weak = cx.weak_entity();
        let (click_path, drop_path, menu_path) = (path.to_string(), path.to_string(), path.to_string());
        let focus = self.focus.clone();
        // Board "connections-rows": the folder at the left, the group's own
        // name (a sub-group shows only its last segment; its whole path is
        // the row's label), the count, and the fold chevron at the right edge.
        let line = GroupRow::new(format!("connections-page-group-line-{path}"), group_name(path))
            .selected(selected)
            .depth(group_depth(path))
            .folded(folded)
            .count(count);
        let line = match renaming {
            Some(input) => line.editing(Input::new(&input).xsmall()),
            None => line,
        };
        let label = format!(
            "Group {}, {}, {}",
            group_label(path),
            if count == 1 { "1 connection".to_string() } else { format!("{count} connections") },
            if folded { "folded" } else { "open" }
        );
        // The row's drops, clicks and menu are on the box around it.
        let row = div()
            .id(ElementId::Name(format!("connections-page-group-{path}").into()))
            .test_support()
            .role(Role::Label)
            .aria_label(label)
            .w_full()
            .h(ListRow::HEIGHT)
            .rounded(theme.radius)
            .cursor_pointer()
            .drag_over::<Dragged>(|s, _, _, cx| s.bg(cx.theme().drop_target).border_1().border_color(cx.theme().ring))
            .on_drop(cx.listener(move |this, d: &Dragged, _, cx| this.move_to_group(d.id, Some(drop_path.clone()), cx)))
            .on_mouse_down(MouseButton::Right, cx.listener({
                let path = path.to_string();
                move |this, _: &MouseDownEvent, window, cx| {
                    this.focus.focus(window, cx);
                    this.selected = Some(Sel::Group(path.clone()));
                    this.menu_row = None;
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.focus.focus(window, cx);
                this.selected = Some(Sel::Group(click_path.clone()));
                let folded = ProfileStore::global(cx).read(cx).is_folded(&click_path);
                this.set_folded(&click_path, !folded, cx);
            }))
            .child(line);
        self.menu_anchor
            .mark(row, selected)
            .context_menu(move |menu, window, cx| group_menu(&weak, &menu_path, &focus, menu, window, cx))
            .into_any_element()
    }

    fn render_conn(&self, id: Uuid, place: Place, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let store = ProfileStore::global(cx);
        let Some(profile) = store.read(cx).profile(id).cloned() else { return div().into_any_element() };
        let open = self.is_open(id);
        let sel = match place {
            Place::Open { .. } => Sel::Open(id),
            Place::List { .. } => Sel::Conn(id),
        };
        let selected = self.selected.as_ref() == Some(&sel);
        let discovery = Discovery::try_global(cx);
        let sign_in = discovery.as_ref().map(|d| d.read(cx).sign_in(id));
        // The database's mark in its brand colour (engine-icons canvas,
        // option A), the same whether open, selected or closed.
        let mark = profile.mark();
        // Only what needs you: not for an open connection, which works.
        let reach = discovery.as_ref().map(|d| d.read(cx).reach(id));
        let status = ConnectionRegistry::global(cx).read(cx).status(id);
        // Open, and its SSH tunnel says nothing just now.
        let silent = ConnectionRegistry::global(cx).read(cx).tunnel_silent(id);
        // The green dot only while its session works.
        let live = open && !silent && matches!(status, ConnStatus::Connected | ConnStatus::Connecting);
        let warning = match &status {
            ConnStatus::Failed(e) => Some(warning_of_failure(e)),
            _ if silent => Some(Warning::NotAnswering),
            _ if open => None,
            _ if reach.as_ref().is_some_and(|r| r.is_not_answering()) => Some(Warning::NotAnswering),
            _ => sign_in.as_ref().and_then(warning_of),
        };
        let warning_id = match place {
            Place::Open { .. } => format!("connections-page-open-warning-{id}"),
            Place::List { .. } => format!("connections-page-warning-{id}"),
        };
        // A refused or missing password: the menu offers Enter password….
        let needs_password = matches!(warning, Some(Warning::Refused | Warning::NoPassword));
        let warning_el = warning.map(|w| {
            let id = ElementId::Name(warning_id.into());
            match w {
                Warning::NotAnswering => StatusDot::new(Tone::Warning).label(w.words()).id(id).into_any_element(),
                _ => div()
                    .id(id)
                    .flex_none()
                    .tooltip(move |window, cx| Tooltip::new(w.words()).build(window, cx))
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(w.color(theme))
                    .child(w.mark())
                    .into_any_element(),
            }
        });
        let renaming = match &self.renaming {
            Some((Renaming::Conn(r), input)) if *r == id && matches!(place, Place::List { .. }) => Some(input.clone()),
            Some((Renaming::Conn(r), input)) if *r == id && !self.lines(cx).iter().any(|l| matches!(l, Line::Conn { id: c, .. } if *c == id)) => {
                Some(input.clone())
            }
            _ => None,
        };
        let env = profile.environment.filter(|e| e.is_marked());
        let name: SharedString = profile.display_name().into();
        let weak = cx.weak_entity();
        let focus = self.focus.clone();
        let element_id = match place {
            Place::Open { .. } => format!("connections-page-open-{id}"),
            Place::List { .. } => format!("connections-page-conn-{id}"),
        };
        // A member stands one level inside its group (the group's own depth).
        let (depth, group) = match &place {
            Place::List { grouped: true, group } => (group.as_deref().map_or(1, |g| group_depth(g) + 1), group.clone()),
            Place::List { group, .. } => (0u8, group.clone()),
            Place::Open { .. } => (0u8, None),
        };
        // Open's words, before the edge column; the state mark is the edge's.
        // A narrow panel keeps its room for the name.
        let narrow = self.narrow;
        let right: Vec<AnyElement> = match place {
            Place::Open { tabs, current } if !narrow => {
                let word = |part: &str, color: Hsla, text: String| {
                    div()
                        .id(ElementId::Name(format!("connections-page-open-{part}-{id}").into()))
                        .test_support()
                        .flex_none()
                        .text_xs()
                        .text_color(color)
                        .child(text)
                        .into_any_element()
                };
                let this = current.then(|| word("this", theme.link, "this tab".to_string()));
                this.into_iter().chain([word("tabs", theme.muted_foreground, tabs_text(tabs))]).collect()
            }
            _ => Vec::new(),
        };
        // The right-edge column holds the state: the green dot of a live
        // session, else a warning (a mark, its words in the tooltip: the
        // name wins the row's width, QA 11e; not answering is an ochre dot),
        // else nothing.
        let edge: AnyElement = if live {
            StatusDot::new(Tone::Success).label("Connected").id(ElementId::Name(format!("connections-page-live-{id}").into())).into_any_element()
        } else {
            warning_el.unwrap_or_else(|| div().into_any_element())
        };
        let row_label = format!(
            "{name}{}, {}",
            profile.environment.filter(|e| e.is_marked()).map(|e| format!(", {}", e.label())).unwrap_or_default(),
            if silent { "not answering" } else if live { "connected" } else { "closed" }
        );
        // The name first, the environment in its own colour after it (whole:
        // a long name gives way, a warning doesn't), the
        // engine mark in the first mark column (its brand colour in every
        // state: open, selected or closed).
        let line = ListRow::new(format!("{element_id}-line"), name.clone())
            .selected(selected)
            .depth(depth)
            .leading(ObjectMark::engine(mark));
        let line = match (renaming, env) {
            (Some(input), _) => line.editing(Input::new(&input).xsmall()),
            (None, Some(e)) => line.after_title(
                div()
                    .id(ElementId::Name(format!("{element_id}-env").into()))
                    .test_support()
                    .aria_label(e.label())
                    .flex_none()
                    .text_xs()
                    .text_color(env_color(e, theme))
                    .child(jnana_ui::environment_word(e, narrow)),
            ),
            (None, None) => line,
        };
        // They give way to the name.
        let line = right.into_iter().fold(line, |line, word| line.aside(word));
        // ⧉ at the row's right end when the same database and user is
        // saved twice with different safety (phase 15f, board 2a); its
        // words in the hover, in the accent colour.
        let twins = crate::twins::twins_of(id, cx);
        let twin_marker = twins.marker().map(|twin| {
            let tip = crate::twins::same_as(&twin.name);
            let marker_id = match place {
                Place::Open { .. } => format!("connections-page-open-twin-{id}"),
                Place::List { .. } => format!("connections-page-twin-{id}"),
            };
            div()
                .id(ElementId::Name(marker_id.into()))
                .flex_none()
                .text_sm()
                .text_color(theme.link)
                .child(crate::twins::TWIN_GLYPH)
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        });
        let dragged = Dragged { id, name: name.clone(), mark };
        let sel_click = sel.clone();
        let sel_right = sel.clone();
        let drop_group = group.clone();
        let in_open = matches!(place, Place::Open { .. });
        let line = match twin_marker {
            Some(marker) => line.trailing(marker),
            None => line,
        };
        // The right-edge column, always there so the dots line up.
        let line = line.trailing(MarkColumn::new(edge));
        // Last, a column of its own on every row: an open connection's ✕,
        // under "Open" only. A click on it never reaches the row.
        let close = matches!(place, Place::Open { .. }).then(|| {
            IconButton::row_end(format!("connections-page-close-{id}"), AppIcon::Close, format!("Close {name}")).on_click(cx.listener(move |_, _, _, cx| {
                cx.stop_propagation();
                cx.emit(ConnectionsPageEvent::Close(id));
            }))
        });
        let line = line.trailing(div().flex_none().w(rems(24. / 15.)).children(close));
        // A question of its SSH tunnel: the row says it on a second line,
        // with the way to answer, as the start page's rows do.
        let waiting = jnana_connections::SshAsks::try_global(cx).and_then(|asks| asks.read(cx).of_profile(id).cloned());
        let line = match &waiting {
            Some(waiting) => {
                let question = waiting.id;
                // The button stands on the second line: the name keeps the
                // first one.
                line.summary(jnana_ui::system::Tone::Warning, jnana_connections::ssh_row_words(waiting)).summary_action(
                    Button::new(SharedString::from(format!("{element_id}-answer")))
                        .outline()
                        .xsmall()
                        .label(jnana_connections::ssh_button_words(waiting))
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            jnana_connections::answer_ssh_wait(question, window, cx);
                        }),
                )
            }
            None => line,
        };
        // The row's drag, drops, clicks, tooltip and menu are on the box
        // around it. Its words (board "connections-rows") are the row's label.
        let row = div()
            .id(ElementId::Name(element_id.into()))
            .test_support()
            .role(Role::Label)
            .aria_label(row_label)
            .w_full()
            // One line's height, but for a row that waits for an answer.
            .when(waiting.is_none(), |row| row.h(ListRow::HEIGHT))
            .rounded(theme.radius)
            .cursor_pointer()
            // Not while its menu is open: it would cover the first item.
            .when(self.menu_row != Some(id), |row| {
                let address = address(&profile);
                row.tooltip(move |window, cx| Tooltip::new(address.clone()).build(window, cx))
            })
            .on_drag(dragged, |d, _, _, cx| cx.new(|_| DragGhost(d.clone())))
            // Dropped on a row of a group: into that group. Open isn't a group.
            .when(!in_open, |row| {
                row.drag_over::<Dragged>(|s, _, _, cx| s.border_b_1().border_color(cx.theme().ring))
                    .on_drop(cx.listener(move |this, d: &Dragged, _, cx| this.move_to_group(d.id, drop_group.clone(), cx)))
            })
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                this.focus.focus(window, cx);
                this.selected = Some(sel_right.clone());
                this.menu_row = Some(id);
                cx.notify();
            }))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.focus.focus(window, cx);
                this.selected = Some(sel_click.clone());
                this.menu_row = None;
                this.open_connection(id, cx);
            }))
            .child(line);
        self.menu_anchor
            .mark(row, selected)
            .context_menu(move |menu, window, cx| conn_menu(&weak, id, open, needs_password, &twins, &focus, menu, window, cx))
            .into_any_element()
    }
}

/// Where a connection row is.
#[derive(Clone, Debug)]
enum Place {
    Open { tabs: usize, current: bool },
    List { grouped: bool, group: Option<String> },
}

impl Render for ConnectionsPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(any(test, feature = "test-support"))]
        PANEL_DRAWS.with(|n| n.set(n.get() + 1));
        // The selected row records its place again, if it is drawn.
        self.menu_anchor.clear();
        let lines = self.lines(cx);
        let header = self.render_header(cx);
        let footer = self.render_footer(cx);
        let rows: Vec<AnyElement> = lines.iter().map(|l| self.render_line(l, cx)).collect();
        let (sidebar, foreground) = {
            let theme = cx.theme();
            (theme.sidebar, theme.sidebar_foreground)
        };
        let filter = self.panel_filter.clone();
        // Edit › Copy (the menu bar): the selected row's name.
        let selected_name = match &self.selected {
            Some(Sel::Group(path)) => Some(group_name(path)),
            _ => self.selected_id().and_then(|id| ProfileStore::global(cx).read(cx).profile(id).map(|p| p.display_name())),
        };
        v_flex()
            .size_full()
            .min_h_0()
            .bg(sidebar)
            .text_color(foreground)
            .child(header)
            .child(
                v_flex()
                    .id("connections-page-list")
                    .key_context(PAGE_CONTEXT)
                    .track_focus(&self.focus)
                    .when_some(selected_name, |el, name| {
                        el.on_action(move |_: &gpui_kit::component::input::Copy, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(name.clone())))
                    })
                    // ⌘F in the list opens the filter (phase 21b).
                    .on_action(move |_: &FocusPanelFilter, window, cx| filter.update(cx, |f, cx| f.show(window, cx)))
                    // ⇧F10: the selected row's menu.
                    .on_action({
                        let anchor = self.menu_anchor.clone();
                        move |_: &OpenContextMenu, window, cx| {
                            anchor.open_menu(window, cx);
                        }
                    })
                    .flex_1()
                    .min_h_0()
                    // 0.5 + a row's 0.5 inset: the marks' column starts 1 rem in,
                    // the panel bar's name with it (board "connections-rows").
                    .px(rems(0.5))
                    .pb(rems(0.5))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .on_action(cx.listener(Self::on_select_prev))
                    .on_action(cx.listener(Self::on_select_next))
                    .on_action(cx.listener(Self::on_fold))
                    .on_action(cx.listener(Self::on_unfold))
                    .on_action(cx.listener(Self::on_open_selected))
                    .on_action(cx.listener(Self::on_edit_selected))
                    .on_action(cx.listener(Self::on_rename_selected))
                    .on_action(cx.listener(Self::on_delete_selected))
                    .on_action(cx.listener(Self::on_cancel_rename))
                    // Dropped below the rows: out of any group.
                    .on_drop(cx.listener(|this, d: &Dragged, _, cx| this.move_to_group(d.id, None, cx)))
                    .children(rows),
            )
            .child(footer)
    }
}

// ---------------------------------------------------------------------------
// Menus
// ---------------------------------------------------------------------------

/// A connection's menu (board `ConnPageManage`, left).
fn conn_menu(
    page: &gpui_kit::WeakEntity<ConnectionsPage>,
    id: Uuid,
    open: bool,
    needs_password: bool,
    twins: &crate::twins::Twins,
    focus: &FocusHandle,
    menu: PopupMenu,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let menu = twin_items(page, id, twins, menu.action_context(focus.clone()));
    let item = |label: &'static str, f: fn(&mut ConnectionsPage, Uuid, &mut Window, &mut Context<ConnectionsPage>)| {
        let page = page.clone();
        PopupMenuItem::new(label).on_click(move |_, window, cx| {
            _ = page.update(cx, |this, cx| f(this, id, window, cx));
        })
    };
    let emit = |label: &'static str, event: fn(Uuid) -> ConnectionsPageEvent| {
        let page = page.clone();
        PopupMenuItem::new(label).on_click(move |_, _, cx| {
            _ = page.update(cx, |_, cx| cx.emit(event(id)));
        })
    };
    let groups: Vec<String> = ProfileStore::global(cx).read(cx).groups().into_iter().map(|(g, _)| g).collect();
    let current = ProfileStore::global(cx).read(cx).profile(id).and_then(|p| p.group.clone());
    let move_page = page.clone();
    let menu = menu
        .action_context(focus.clone())
        .item(emit(if open { "Switch to its tab" } else { "Connect" }, ConnectionsPageEvent::Open).action(Box::new(OpenSelected)))
        // The prompt with the field focused; it connects with what was typed.
        .when(needs_password, |menu| {
            menu.item(
                PopupMenuItem::new("Enter password…")
                    .on_click(move |_, window, cx| jnana_connections::password_prompt::enter_password(id, window, cx)),
            )
        })
        .item(emit("New query tab in it", ConnectionsPageEvent::NewQueryTab))
        .item(emit("New terminal in it", ConnectionsPageEvent::NewTerminal))
        .separator()
        .item(
            PopupMenuItem::new("Edit connection…")
                .action(Box::new(EditSelected))
                .on_click(move |_, window, cx| open_connection_dialog(Mode::Edit(id, None), window, cx)),
        )
        .item(item("Rename", |this, id, window, cx| this.start_rename(Renaming::Conn(id), window, cx)).action(Box::new(RenameSelected)))
        .item(PopupMenuItem::new("Duplicate…").on_click(move |_, window, cx| open_connection_dialog(Mode::Duplicate(id), window, cx)))
        .submenu("Move to group", window, cx, move |menu, _, _| {
            let mut menu = menu;
            for g in &groups {
                let page = move_page.clone();
                let target = g.clone();
                menu = menu.item(PopupMenuItem::new(group_label(g)).checked(current.as_deref() == Some(g.as_str())).on_click(
                    move |_, _, cx| {
                        _ = page.update(cx, |this, cx| this.move_to_group(id, Some(target.clone()), cx));
                    },
                ));
            }
            let page = move_page.clone();
            let new_page = move_page.clone();
            menu.separator()
                .item(PopupMenuItem::new("No group").checked(current.is_none()).on_click(move |_, _, cx| {
                    _ = page.update(cx, |this, cx| this.move_to_group(id, None, cx));
                }))
                .item(PopupMenuItem::new("New group…").on_click(move |_, window, cx| {
                    _ = new_page.update(cx, |this, cx| {
                        let groups: Vec<String> = ProfileStore::global(cx).read(cx).groups().into_iter().map(|(g, _)| g).collect();
                        let name = new_group_name(&groups, None);
                        let path = ProfileStore::global(cx).update(cx, |s, cx| s.add_group(&name, cx));
                        if let Some(path) = path {
                            this.move_to_group(id, Some(path.clone()), cx);
                            this.select(Sel::Group(path.clone()), cx);
                            this.start_rename(Renaming::Group(path), window, cx);
                        }
                    });
                }))
        })
        .item(PopupMenuItem::new("Check again").on_click(move |_, _, cx| {
            // Knocks on this connection's server once (never a sign-in).
            if let Some(d) = Discovery::try_global(cx) {
                d.update(cx, |d, cx| d.check_one(id, cx));
            }
        }))
        .item(PopupMenuItem::new("Copy connection string").on_click(move |_, _, cx| {
            if let Some(p) = ProfileStore::global(cx).read(cx).profile(id) {
                cx.write_to_clipboard(ClipboardItem::new_string(p.to_url(false)));
            }
        }))
        .separator();
    let connected = ConnectionRegistry::global(cx).read(cx).status(id) == ConnStatus::Connected;
    let menu = if open && connected { menu.item(emit("End session, keep tabs", ConnectionsPageEvent::EndSession)) } else { menu };
    let menu = menu.item(
        MenuRow::new("conn-menu-delete", "Delete…")
            .danger()
            .into_item(cx)
            .action(Box::new(DeleteSelected))
            .on_click(move |_, window, cx| jnana_connections::confirm_delete_connection(id, window, cx)),
    );
    // Last and apart.
    if open { menu.separator().item(emit("Close connection", ConnectionsPageEvent::Close)) } else { menu }
}

/// The row menu's first lines for a connection saved twice (phase 15f,
/// board 2a): "⧉ Same as {other}: same database and user" ("… and N more"
/// when saved more than twice), one "Merge with {other}…" per twin
/// (kept-both pairs too: how the user changes their mind), then
/// "Undo merge" on the kept connection while the store still holds that
/// Undo; a separator before the usual items. Nothing for other rows.
fn twin_items(page: &gpui_kit::WeakEntity<ConnectionsPage>, id: Uuid, twins: &crate::twins::Twins, menu: PopupMenu) -> PopupMenu {
    let entries = twin_entries(twins);
    if entries.is_empty() {
        return menu;
    }
    let mut menu = menu;
    for entry in entries {
        menu = match entry {
            TwinEntry::Note(text) => menu.item(PopupMenuItem::label(text)),
            TwinEntry::Merge { other, label } => {
                let page = page.clone();
                menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
                    _ = page.update(cx, |_, cx| cx.emit(ConnectionsPageEvent::MergeWith { id, other }));
                }))
            }
            TwinEntry::Undo => {
                let page = page.clone();
                menu.item(PopupMenuItem::new(crate::twins::UNDO_MERGE).on_click(move |_, _, cx| {
                    _ = page.update(cx, |_, cx| cx.emit(ConnectionsPageEvent::UndoMerge { kept: id }));
                }))
            }
        };
    }
    menu.separator()
}

/// One of the twin lines at the top of a row menu, as data.
#[derive(Clone, Debug, PartialEq, Eq)]
enum TwinEntry {
    Note(String),
    Merge { other: Uuid, label: String },
    Undo,
}

/// The twin lines a row menu starts with, in the canvas order: the note,
/// Merge with…, Undo merge.
fn twin_entries(twins: &crate::twins::Twins) -> Vec<TwinEntry> {
    let mut out = Vec::new();
    if let Some(note) = twins.note() {
        out.push(TwinEntry::Note(format!("{} {note}", crate::twins::TWIN_GLYPH)));
    }
    // One "Merge with…" per twin: a connection saved three times has two.
    for twin in twins.menu_twins() {
        out.push(TwinEntry::Merge { other: twin.id, label: crate::twins::merge_label(&twin.name) });
    }
    if twins.can_undo {
        out.push(TwinEntry::Undo);
    }
    out
}

/// A group's menu (board `ConnPageManage`, right).
fn group_menu(
    page: &gpui_kit::WeakEntity<ConnectionsPage>,
    path: &str,
    focus: &FocusHandle,
    menu: PopupMenu,
    _: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let label = group_label(path);
    let item = |text: String, f: fn(&mut ConnectionsPage, &str, &mut Window, &mut Context<ConnectionsPage>)| {
        let page = page.clone();
        let path = path.to_string();
        PopupMenuItem::new(text).on_click(move |_, window, cx| {
            _ = page.update(cx, |this, cx| f(this, &path, window, cx));
        })
    };
    let ungroup_path = path.to_string();
    menu.action_context(focus.clone())
        .item(item(format!("New connection in {label}"), |_, path, window, cx| {
            jnana_connections::open_new_connection_in(Some(path.to_string()), window, cx)
        }))
        .item(item(format!("New group inside {label}"), |this, path, window, cx| {
            this.new_group(Some(path.to_string()), window, cx)
        }))
        .separator()
        .item(
            item("Rename group".into(), |this, path, window, cx| this.start_rename(Renaming::Group(path.to_string()), window, cx))
                .action(Box::new(RenameSelected)),
        )
        .item(item("Fold all groups".into(), |this, _, _, cx| this.fold_all(cx)))
        .separator()
        .item(
            MenuRow::new("group-menu-ungroup", "Ungroup")
                .hint("keeps its connections")
                .on_click(move |_, _, cx| ProfileStore::global(cx).update(cx, |s, cx| s.ungroup(&ungroup_path, cx)))
                .into_item(cx),
        )
        .item({
            let page = page.clone();
            let path = path.to_string();
            MenuRow::new("group-menu-delete", "Delete group…")
                .danger()
                .on_click(move |_, window, cx| {
                    _ = page.update(cx, |this, cx| this.ask_delete_group(path.clone(), window, cx));
                })
                .into_item(cx)
        })
}

// ---------------------------------------------------------------------------
// Small pieces
// ---------------------------------------------------------------------------

fn env_color(env: Environment, theme: &Theme) -> Hsla {
    match env {
        Environment::Production => theme.danger,
        _ => theme.warning,
    }
}

/// `host:port/database`, the row's tooltip.
fn address(p: &ConnectionProfile) -> SharedString {
    let mut s = if p.host.is_empty() { String::new() } else { format!("{}:{}", p.host, p.port) };
    if !p.database.is_empty() {
        if !s.is_empty() {
            s.push('/');
        }
        s.push_str(&p.database);
    }
    s.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn twin(name: &str, kept_both: bool, safety_differs: bool) -> crate::twins::Twin {
        crate::twins::Twin { id: Uuid::new_v4(), name: name.to_string().into(), kept_both, safety_differs }
    }

    #[test]
    fn a_twins_menu_starts_with_the_note_and_merge_as_drawn() {
        let ledger = twin("Ledger", false, true);
        let twins = crate::twins::Twins { twins: vec![ledger.clone()], can_undo: false };
        assert_eq!(
            twin_entries(&twins),
            vec![
                TwinEntry::Note("⧉ Same as Ledger: same database and user".into()),
                TwinEntry::Merge { other: ledger.id, label: "Merge with Ledger…".into() },
            ],
            "board 2a: note, Merge with…, then the separator and Connect…"
        );
    }

    #[test]
    fn three_copies_offer_a_merge_with_each_other_copy() {
        let (a, b) = (twin("A", false, false), twin("B", false, false));
        let twins = crate::twins::Twins { twins: vec![a.clone(), b.clone()], can_undo: false };
        assert_eq!(
            twin_entries(&twins),
            vec![
                TwinEntry::Note("⧉ Same as A and 1 more: same database and user".into()),
                TwinEntry::Merge { other: a.id, label: "Merge with A…".into() },
                TwinEntry::Merge { other: b.id, label: "Merge with B…".into() },
            ]
        );
    }

    #[test]
    fn a_kept_both_pair_keeps_merge_with_in_its_menu() {
        let admin = twin("Ledger admin", true, true);
        let twins = crate::twins::Twins { twins: vec![admin.clone()], can_undo: false };
        assert!(twins.marker().is_none());
        assert!(twin_entries(&twins).contains(&TwinEntry::Merge { other: admin.id, label: "Merge with Ledger admin…".into() }));
    }

    #[test]
    fn undo_merge_only_while_the_store_holds_the_undo() {
        let merged = crate::twins::Twins { twins: Vec::new(), can_undo: true };
        assert_eq!(twin_entries(&merged), vec![TwinEntry::Undo], "the kept connection, toast gone");
        assert!(twin_entries(&crate::twins::Twins::default()).is_empty(), "no twin, no undo: the usual menu");
    }

    fn conn(name: &str, group: Option<&str>) -> Facts {
        Facts {
            id: Uuid::new_v4(),
            name: name.into(),
            group: group.map(String::from),
            host: "localhost".into(),
            database: "shop".into(),
        }
    }

    fn names(lines: &[Line], profiles: &[Facts]) -> Vec<String> {
        let name = |id: &Uuid| profiles.iter().find(|p| p.id == *id).map(|p| p.name.clone()).unwrap_or_default();
        lines
            .iter()
            .map(|l| match l {
                Line::OpenHeader { tabs } => format!("## Open {}", tabs_text(*tabs)),
                Line::Open { id, current, .. } => format!("open {}{}", name(id), if *current { " (this tab)" } else { "" }),
                Line::AllHeader { connections, groups } => format!("## All connections {}", all_meta(*connections, *groups)),
                Line::Group { path, count, folded } => format!("{} {} {count}", if *folded { "▸" } else { "▾" }, group_label(path)),
                Line::Empty { .. } => "  (empty)".into(),
                Line::LooseHeader => "## No group".into(),
                Line::Conn { id, group: Some(_) } => format!("  {}", name(id)),
                Line::Conn { id, group: None } => name(id),
                Line::NoMatch => "no match".into(),
            })
            .collect()
    }

    fn board() -> (Vec<Facts>, Vec<String>) {
        let profiles = vec![
            conn("shop-pg", Some("Shop")),
            conn("shop-prod", Some("Shop")),
            conn("shop-staging", Some("Shop")),
            conn("shop-api", Some("Shop")),
            conn("BILL", Some("Billing")),
            conn("billing-aws", Some("Billing")),
            conn("ledger", Some("prod/finance")),
            conn("payroll", Some("prod/finance")),
            conn("ora-free", None),
            conn("reports", None),
        ];
        (profiles, vec!["Shop".into(), "Billing".into(), "prod/finance".into()])
    }

    #[test]
    fn open_first_then_every_connection_by_group() {
        let (profiles, groups) = board();
        let open = [
            OpenConnection { id: profiles[0].id, tabs: 4, current: true },
            OpenConnection { id: profiles[1].id, tabs: 2, current: false },
        ];
        let folded = |g: &str| g == "prod/finance";
        let lines = lines(&profiles, &groups, &open, &folded, "");
        assert_eq!(
            names(&lines, &profiles),
            vec![
                "## Open 6 tabs",
                "open shop-pg (this tab)",
                "open shop-prod",
                "## All connections 10 in 3 groups",
                "▾ Shop 4",
                "  shop-pg",
                "  shop-prod",
                "  shop-staging",
                "  shop-api",
                "▾ Billing 2",
                "  BILL",
                "  billing-aws",
                "▸ prod / finance 2",
                "## No group",
                "ora-free",
                "reports",
            ],
            "board ConnPage: open ones are in their groups too"
        );
        assert_eq!(lines[1].sel(), Some(Sel::Open(profiles[0].id)));
        assert_eq!(lines[4].sel(), Some(Sel::Group("Shop".into())));
    }

    #[test]
    fn an_empty_group_says_so() {
        let (profiles, mut groups) = board();
        groups.push("Reports".into());
        let lines = lines(&profiles, &groups, &[], &|_| false, "");
        let shown = names(&lines, &profiles);
        let at = shown.iter().position(|l| l == "▾ Reports 0").expect("listed");
        assert_eq!(shown[at + 1], "  (empty)");
        assert_eq!(shown[0], "## All connections 10 in 4 groups", "board ConnPageManage");
    }

    #[test]
    fn the_filter_finds_names_groups_hosts_and_databases() {
        let (mut profiles, groups) = board();
        profiles[9].host = "reports.internal".into();
        let folded = |_: &str| true;
        // A group's name lists all of it, folded or not.
        let by_group = lines(&profiles, &groups, &[], &folded, "BILLING");
        assert_eq!(names(&by_group, &profiles), vec!["## All connections 2 in 1 group", "▾ Billing 2", "  BILL", "  billing-aws"]);
        // A name inside a folded group opens it.
        let by_name = lines(&profiles, &groups, &[], &folded, "ledg");
        assert_eq!(names(&by_name, &profiles), vec!["## All connections 1 in 1 group", "▾ prod / finance 1", "  ledger"]);
        let by_host = lines(&profiles, &groups, &[], &folded, "internal");
        assert_eq!(names(&by_host, &profiles), vec!["## All connections 1", "reports"]);
        assert_eq!(lines(&profiles, &groups, &[], &folded, "zzz"), vec![Line::NoMatch]);
        // A nested group answers to its path as shown.
        let nested = lines(&profiles, &groups, &[], &folded, "prod / fin");
        assert_eq!(nested.len(), 4);
    }

    #[test]
    fn rows_only_warn() {
        assert_eq!(warning_of(&SignIn::Refused { message: String::new(), server: None }), Some(Warning::Refused));
        assert_eq!(warning_of(&SignIn::NoPassword), Some(Warning::NoPassword));
        assert_eq!(warning_of(&SignIn::Unreachable { message: String::new() }), Some(Warning::NotAnswering));
        assert_eq!(Warning::NotAnswering.words(), "Not answering", "board ConnReachEntry: was “can’t reach”");
        assert_eq!(warning_of(&SignIn::Untried), None);
        // An open connection whose connect failed (QA 11e).
        assert_eq!(warning_of_failure("Rejected for user postgres. Check the password."), Warning::Refused);
        assert_eq!(warning_of_failure("Connection refused (os error 111)"), Warning::NotAnswering);
        assert_eq!(warning_of_failure("server requires SSL"), Warning::Failed);
        assert_eq!(warning_of(&SignIn::Trying), None);
        // Marks with their words in the tooltip (QA 11e: the name wins).
        assert_eq!((Warning::Refused.mark(), Warning::Refused.words()), ("✕", "Password refused"));
        assert_eq!((Warning::NoPassword.mark(), Warning::NoPassword.words()), ("!", "Needs a password"));
    }

    #[test]
    fn small_texts_read_as_drawn() {
        assert_eq!(tabs_text(1), "1 tab");
        assert_eq!(tabs_text(3), "3 tabs");
        assert_eq!(all_meta(12, 3), "12 in 3 groups");
        assert_eq!(all_meta(4, 0), "4");
        assert_eq!(footer_text(false, 17, 17, true, Some(150)), "Looked for databases on this computer 2 min ago.");
        assert_eq!(footer_text(true, 9, 17, true, None), "Looking for databases on this computer: 9 of 17 places.");
        assert_eq!(footer_text(false, 17, 17, true, None), "Looked for databases on this computer.", "QA 11e: scanned, no time kept");
        assert_eq!(footer_text(false, 0, 17, false, None), "Jnana hasn’t looked for databases on this computer yet.");
        assert_eq!(ago(90_000), "yesterday");
        let groups = vec!["New group".to_string(), "Shop/New group".to_string()];
        assert_eq!(new_group_name(&groups, None), "New group 2");
        assert_eq!(new_group_name(&groups, Some("Billing")), "Billing/New group");
        assert_eq!(new_group_name(&groups, Some("Shop")), "Shop/New group 2");
        assert_eq!(renamed_path(" prod / live "), Some("prod/live".into()));
        assert_eq!(renamed_path(" / "), None);
    }
}
