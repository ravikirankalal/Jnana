//! The New / Edit / Duplicate connection dialog: its state and what each
//! action does to it.
//!
//! One entity, [`ConnectionDialog`], has two steps: the form (Connect checks
//! the connection, then saves) and Where to start. The form is one frame for
//! New, Edit and Duplicate: a list of pages at the left (Connection, Safety,
//! SSH tunnel, TLS, the engine's session, Connections), the page at the
//! right; it opens on Connection (board `connection-form`). The dialog
//! surface is the kit's `Dialog`; its header and footer are built from the
//! entity's state on every frame so they stay fixed.
//!
//! Children: `connection_page` draws page 1 and its result band; `log` the
//! connection's steps and the line above them; `render` the header, footer,
//! page list, other pages and Where to start; `find_local` the local scan's
//! list; `logic` the words and decisions; `pickers` the fields' lists; `style`
//! shared presentation; `twin` the "Already saved as" line.
//!
//! Not here: the window's start view (`crate::start_view`) or the profile
//! store (`crate::profiles`).

mod connection_page;
mod find_local;
mod log;
pub(crate) mod logic;
pub(crate) mod pickers;
mod render;
mod style;
pub(crate) mod twin;
pub(crate) mod tunnel;
#[cfg(test)]
mod ui_tests;

use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::component::{
    ActiveTheme as _, WindowExt as _,
    input::{InputEvent, InputState},
    list::ListState,
    select::{SelectEvent, SelectState},
};
use gpui_kit::{
    App, AppContext as _, ClipboardItem, ParentElement as _, Styled as _, Context, Entity, FocusHandle, Focusable as _, SharedString, Subscription, Task,
    Window, actions,
};
use jnana_db::{
    Connection, ConnectionProfile, Engine, Environment, OracleConnectAs, OracleConnectBy, PasswordSource, SshAuth, SshHop,
    SshTunnel, TabColor, TlsMode,
};
use jnana_ui::system::{Answers, DialogWords, Question as _, YesOrNo};
use uuid::Uuid;

use crate::{ConnectionRegistry, ProfileStore, StatementLog};
use crate::core_api::{self, ConnectError, Fix, Found, Listed, Stage, StageState, TnsAlias};

/// How a step stands; `Done` and `Failed` carry its time (zero: not timed by
/// itself) and the short detail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RowState {
    /// Since when, and what it waits its turn for, while it does.
    Running(Instant, Option<String>),
    Done { took: Duration, detail: String },
    Failed { took: Duration, detail: String },
    /// Not part of this connection (TLS off).
    Off,
    /// Not reached.
    Skipped,
}

impl From<StageState> for RowState {
    fn from(s: StageState) -> Self {
        match s {
            StageState::Running => RowState::Running(Instant::now(), None),
            StageState::Queued { said } => RowState::Running(Instant::now(), Some(said)),
            StageState::Done { elapsed, detail } => RowState::Done { took: elapsed, detail },
            StageState::Failed { elapsed, detail } => RowState::Failed { took: elapsed, detail },
            StageState::Off => RowState::Off,
            StageState::Skipped => RowState::Skipped,
        }
    }
}
use find_local::{FindEvent, FindPanel};
use logic::{ErrorCopy, LogFix, Page, SectionKey};
use pickers::{RecentHostsDelegate, TnsItem};

actions!(connection_dialog, [
    /// Fill the form from the clipboard (⌘V anywhere in the empty dialog).
    PasteConnectionString
]);

/// The key context of the dialog and the start screen.
pub(crate) const CONTEXT: &str = "ConnectionDialog";

/// Binds ⌘V (Ctrl+V) to [`PasteConnectionString`] where no text field has
/// focus; a focused field keeps its own paste.
pub(crate) fn bind_keys(cx: &mut App) {
    cx.bind_keys([jnana_ui::actions::key_binding("secondary-v", Box::new(PasteConnectionString), Some(CONTEXT), cx)]);
}

/// An Advanced section the Edit dialog can open on ("Edit SSH…" from a tunnel error).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Section {
    Ssh,
    Tls,
    Safety,
    /// The query connection pool's limit (phase 5a).
    Connections,
    /// The engine's own settings (PostgreSQL settings, character set, wallet).
    Engine,
    SessionSql,
    PasswordSource,
    /// The Connection page with the password field focused ("Enter
    /// password…" on a found connection without a working one).
    Password,
}

/// What the dialog is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    New,
    /// Edit a saved connection, optionally opened on one Advanced section.
    Edit(Uuid, Option<Section>),
    /// A copy of a saved connection, without its password.
    Duplicate(Uuid),
}

/// The phase 2 signature: `None` is New, `Some(id)` is Edit.
impl From<Option<Uuid>> for Mode {
    fn from(edit: Option<Uuid>) -> Self {
        match edit {
            Some(id) => Mode::Edit(id, None),
            None => Mode::New,
        }
    }
}

/// Opens the connection dialog. Accepts a [`Mode`], or the phase 2
/// `Option<Uuid>` (`None` new, `Some(id)` edit).
pub fn open_connection_dialog(mode: impl Into<Mode>, window: &mut Window, cx: &mut App) {
    open_with(mode.into(), Entry::BLANK, false, window, cx);
}

#[cfg(test)]
pub(crate) fn open_for_test(mode: Mode, window: &mut Window, cx: &mut App) -> Entity<ConnectionDialog> {
    open_with(mode, Entry::BLANK, false, window, cx)
}

/// New connection with its Group set to `group` (the Connections page's
/// "New connection in Billing").
pub fn open_new_connection_in(group: Option<String>, window: &mut Window, cx: &mut App) {
    let dialog = open_with(Mode::New, Entry::BLANK, false, window, cx);
    dialog.update(cx, |d, cx| {
        d.preset_group = group.as_deref().and_then(crate::normalize_group);
        let label = d.preset_group.as_deref().map(crate::group_label).unwrap_or_default();
        d.inputs.group.update(cx, |s, cx| s.set_value(label, window, cx));
    });
}

/// Delete connection `id`, asking first (its scratch file kept unless the
/// user unticks it; scripts and History stay).
pub fn confirm_delete_connection(id: Uuid, window: &mut Window, cx: &mut App) {
    let Some(profile) = ProfileStore::global(cx).read(cx).profile(id).cloned() else { return };
    ConnectionDialog::ask_delete(id, profile.display_name(), false, window, cx);
}

/// Where a New dialog starts.
#[derive(Debug, Clone)]
pub(crate) enum Entry {
    /// The empty form for an engine.
    Engine(Engine),
    /// A pasted string, already read.
    Pasted(core_api::ParsedConnection),
    /// A database found on this computer.
    Local(Found),
}

impl Entry {
    /// New with nothing said: PostgreSQL, the engine a choice on the page.
    pub(crate) const BLANK: Entry = Entry::Engine(Engine::Postgres);
}

/// Opens the dialog at `entry`; `connect` starts connecting at once (Enter on
/// a typed string in the first-run window).
pub(crate) fn open_with(mode: Mode, entry: Entry, connect: bool, window: &mut Window, cx: &mut App) -> Entity<ConnectionDialog> {
    if let Mode::Edit(id, _) = mode {
        ProfileStore::global(cx).update(cx, |s, cx| s.take_up(id, cx));
    }
    let dialog_view = cx.new(|cx| {
        let mut this = ConnectionDialog::new(mode, entry, window, cx);
        if connect && this.step == Step::Form {
            this.connect(false, window, cx);
        }
        this
    });
    // The kit keeps the dialog inside a smaller window.
    let width = style::cv(style::DIALOG_WIDTH).to_pixels(window.rem_size());
    let view = dialog_view.clone();
    window.open_dialog(cx, move |dialog, window, cx| {
        let ok = view.clone();
        let cancel = view.clone();
        let popover = cx.theme().popover;
        dialog
            .w(width)
            .p_0()
            .gap_0()
            .bg(popover)
            .close_button(false)
            .title(render::header(&view, window, cx))
            .footer(Answers::new(render::footer(&view, window, cx)))
            .on_ok(move |_, window, cx| {
                ok.update(cx, |this, cx| this.confirm(window, cx));
                false
            })
            .on_cancel(move |_, window, cx| cancel.update(cx, |this, cx| this.escape(window, cx)))
            .child(view.clone())
    });
    dialog_view
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    Form,
    /// Connected and saved: where its first tab opens.
    Pick,
}

pub(crate) enum Kind {
    New,
    Edit { original: ConnectionProfile, open: bool },
    Duplicate { source: String, source_id: Uuid, from_edit: Option<Uuid> },
}

/// How the form was filled, for its note and subtitle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Origin {
    Manual,
    Paste,
    /// "PostgreSQL 16.4".
    Local(String),
    Existing,
}

/// One step of the connection; `None` is waiting.
#[derive(Debug, Clone)]
pub(crate) struct Row {
    pub stage: Stage,
    pub state: Option<RowState>,
}

/// The last Test or Connect. `test_only`: what was asked, so a fix's retry
/// asks the same.
pub(crate) enum Attempt {
    Idle,
    Running { rows: Vec<Row>, test_only: bool, started: Instant },
    /// It connected: a test, or a Connect going on to save.
    Tested { rows: Vec<Row>, server: String, took: Duration, profile: ConnectionProfile },
    Failed { rows: Vec<Row>, error: ConnectError, copy: ErrorCopy, profile: ConnectionProfile, test_only: bool, took: Duration },
}

impl Attempt {
    pub fn rows(&self) -> Option<&[Row]> {
        match self {
            Attempt::Idle => None,
            Attempt::Running { rows, .. } | Attempt::Tested { rows, .. } | Attempt::Failed { rows, .. } => Some(rows),
        }
    }

    pub fn is_running(&self) -> bool {
        matches!(self, Attempt::Running { .. })
    }

    pub fn error(&self) -> Option<&ErrorCopy> {
        match self {
            Attempt::Failed { copy, .. } => Some(copy),
            _ => None,
        }
    }
}

/// A list that loads.
pub(crate) enum Loading<T> {
    Idle,
    Busy,
    Ready(T),
    Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SshKind {
    KeyFile,
    Agent,
    Password,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Focus {
    Host,
    Port,
    Database,
    Password,
    SshHost,
    RowLimit,
    Timeout,
    PickFilter,
    Cancel,
    /// The scan's list: its first button.
    Find,
    /// The footer's "Look for databases…".
    FindButton,
}

/// The text fields, each a retained kit input.
pub(crate) struct Inputs {
    pub name: Entity<InputState>,
    pub host: Entity<InputState>,
    pub database: Entity<InputState>,
    pub user: Entity<InputState>,
    pub password: Entity<InputState>,
    pub ssh_host: Entity<InputState>,
    pub ssh_port: Entity<InputState>,
    pub ssh_user: Entity<InputState>,
    pub ssh_key: Entity<InputState>,
    pub ssh_secret: Entity<InputState>,
    pub jump: Entity<InputState>,
    pub tls_ca: Entity<InputState>,
    pub tls_cert: Entity<InputState>,
    pub tls_key: Entity<InputState>,
    pub row_limit: Entity<InputState>,
    pub timeout: Entity<InputState>,
    /// Connections → Query connections (1–16, with − and +).
    pub sessions: Entity<InputState>,
    pub pg_search_path: Entity<InputState>,
    pub pg_app_name: Entity<InputState>,
    pub session_sql: Entity<InputState>,
    pub my_charset: Entity<InputState>,
    pub my_collation: Entity<InputState>,
    pub my_time_zone: Entity<InputState>,
    pub my_sql_mode: Entity<InputState>,
    pub ora_wallet: Entity<InputState>,
    pub nls_date: Entity<InputState>,
    pub nls_timestamp: Entity<InputState>,
    pub nls_numeric: Entity<InputState>,
    pub pick_filter: Entity<InputState>,
    /// Group (phase 11f): a group path, typed or chosen from its list.
    pub group: Entity<InputState>,
    /// Opens in (phase 11f): the schema tabs and the sidebar start in.
    pub opens_in: Entity<InputState>,
    /// The connection string, typed or pasted (New and Duplicate).
    pub address: Entity<InputState>,
    /// The server's port; empty is the engine's default.
    pub port: Entity<InputState>,
    /// A TNS alias's host and port, read only.
    pub alias_host: Entity<InputState>,
    pub alias_port: Entity<InputState>,
}

/// The NLS settings the dialog offers, in order.
pub(crate) const NLS_KEYS: [&str; 3] = ["NLS_DATE_FORMAT", "NLS_TIMESTAMP_FORMAT", "NLS_NUMERIC_CHARACTERS"];

pub struct ConnectionDialog {
    /// The dialog's latest-wins slot for its database and schema lists.
    pub(crate) meta_slot: jnana_db::MetaSlot,
    pub(crate) kind: Kind,
    pub(crate) step: Step,
    pub(crate) origin: Origin,
    /// Everything that isn't a text field: engine, TLS mode, SSH on/off,
    /// switches, choices. Text fields are merged in by [`Self::collect`].
    pub(crate) profile: ConnectionProfile,
    /// The local scan, shown in the form's place while `finding`.
    pub(crate) find: Entity<FindPanel>,
    pub(crate) finding: bool,
    /// Why the typed or pasted string couldn't be read.
    pub(crate) address_error: Option<String>,
    /// How long the string was at its last change: more than one character
    /// at once is a paste.
    address_len: usize,
    /// Text typed into the line and not read yet.
    address_unread: bool,
    /// The same length for Host, where a whole string may be pasted too.
    host_len: usize,
    /// Host was typed in since its "host:port" was last split.
    host_typed: bool,
    /// What the footer says after Stop: the step the connect was at.
    pub(crate) stopped: Option<String>,
    /// The footer's "Look for databases…", where Esc from the scan's list
    /// returns.
    pub(crate) find_focus: FocusHandle,
    pub(crate) inputs: Inputs,
    pub(crate) recent: Entity<ListState<RecentHostsDelegate>>,
    pub(crate) group_list: Entity<ListState<pickers::GroupsDelegate>>,
    pub(crate) schema_list: Entity<ListState<pickers::SchemasDelegate>>,
    /// New connection in a group (the Connections page's group menu): the
    /// Group a new form starts with.
    pub(crate) preset_group: Option<String>,
    pub(crate) tns: Entity<SelectState<Vec<TnsItem>>>,
    pub(crate) tns_aliases: Vec<TnsAlias>,
    /// Whether the user picked a reconnect mode; until then it follows the
    /// environment's default (Production: Manual).
    pub(crate) reconnect_chosen: bool,
    /// The page shown at the right.
    pub(crate) page: Page,
    /// Whether the user chose the environment; until then a New connection's
    /// follows its host.
    pub(crate) env_chosen: bool,
    pub(crate) ssh_on: bool,
    pub(crate) ssh_kind: SshKind,
    pub(crate) jumps: Vec<SshHop>,
    pub(crate) adding_jump: bool,
    pub(crate) tunnel: tunnel::TunnelTest,
    pub(crate) attempt: Attempt,
    /// The user hid the steps: the fields are back, one line stays.
    pub(crate) log_hidden: bool,
    /// A message for a field that can't be read ("Port must be…").
    pub(crate) field_error: Option<(Focus, String)>,
    pub(crate) advanced_error: Option<String>,
    /// The session Connect opened, kept until Save and open.
    pub(crate) held: Option<Arc<Connection>>,
    /// "Connected · PostgreSQL 16.4 · 12 ms".
    pub(crate) connected: Option<String>,
    pub(crate) databases: Loading<Vec<Listed>>,
    pub(crate) schemas: Loading<Vec<Listed>>,
    pub(crate) picked_db: Option<String>,
    pub(crate) picked_schema: Option<String>,
    pub(crate) pending_focus: Option<Focus>,
    /// Connected and saved with nothing to pick: open it on the next frame
    /// (closing the dialog needs the window).
    pub(crate) pending_finish: bool,
    /// The suggested name last shown in an empty Name.
    name_placeholder_shown: String,
    pub(crate) cancel_focus: FocusHandle,
    pub(crate) focus_handle: FocusHandle,
    pub(crate) copied_at: Option<std::time::Instant>,
    tasks: Vec<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl ConnectionDialog {
    pub(crate) fn new(mode: Mode, entry: Entry, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let connections = ConnectionRegistry::global(cx);
        let input = |placeholder: &str, window: &mut Window, cx: &mut Context<Self>| {
            let placeholder = placeholder.to_string();
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
        };
        let inputs = Inputs {
            name: input("", window, cx),
            host: input("localhost", window, cx),
            database: input("Choose after connecting", window, cx),
            user: input("postgres", window, cx),
            password: cx.new(|cx| InputState::new(window, cx).masked(true)),
            ssh_host: input("bastion.example.com", window, cx),
            ssh_port: input("22", window, cx),
            ssh_user: input("", window, cx),
            ssh_key: input("~/.ssh/id_ed25519", window, cx),
            ssh_secret: cx.new(|cx| InputState::new(window, cx).masked(true)),
            jump: input("user@jump.example.com:22", window, cx),
            tls_ca: input("System certificates", window, cx),
            tls_cert: input("Optional", window, cx),
            tls_key: input("Optional", window, cx),
            row_limit: input("", window, cx),
            sessions: cx.new(|cx| InputState::new(window, cx).step(1.).min(1.).max(16.)),
            timeout: input("None", window, cx),
            pg_search_path: input("Server’s default", window, cx),
            pg_app_name: input("jnana", window, cx),
            session_sql: input("SET ROLE reporting;", window, cx),
            my_charset: input("utf8mb4", window, cx),
            my_collation: input("Character set’s default", window, cx),
            my_time_zone: input("Server’s", window, cx),
            my_sql_mode: input("Server default", window, cx),
            ora_wallet: input("Optional", window, cx),
            nls_date: input("Session default", window, cx),
            nls_timestamp: input("Session default", window, cx),
            nls_numeric: input("Session default", window, cx),
            pick_filter: input("Filter", window, cx),
            group: input("No group", window, cx),
            opens_in: input("Server default", window, cx),
            address: input("Paste a connection string, or fill in the details", window, cx),
            port: input("5432", window, cx),
            alias_host: input("", window, cx),
            alias_port: input("", window, cx),
        };
        let row_limit = connections.read(cx).row_limit(cx);
        inputs.row_limit.update(cx, |s, cx| s.set_placeholder(logic::thousands(row_limit), window, cx));

        let hosts = ProfileStore::global(cx).read(cx).recent_hosts();
        let host_input = inputs.host.clone();
        let recent = cx.new(|cx| ListState::new(RecentHostsDelegate::new(hosts, host_input), window, cx));
        let group_list = {
            let groups = ProfileStore::global(cx).read(cx).groups();
            let input = inputs.group.clone();
            cx.new(|cx| ListState::new(pickers::GroupsDelegate::new(groups, input), window, cx))
        };
        let schema_list = {
            let input = inputs.opens_in.clone();
            cx.new(|cx| ListState::new(pickers::SchemasDelegate::new(input), window, cx))
        };
        let tns_aliases = core_api::aliases();
        let items: Vec<TnsItem> = tns_aliases.iter().map(TnsItem::from).collect();
        let tns = cx.new(|cx| SelectState::new(items, None, window, cx));
        let find = cx.new(FindPanel::new);

        let mut subscriptions = vec![
            cx.subscribe_in(&find, window, |this, _, event: &FindEvent, window, cx| this.on_find_event(event.clone(), window, cx)),
            cx.subscribe_in(&inputs.address, window, |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => this.address_changed(false, window, cx),
                InputEvent::PressEnter { .. } => {
                    this.address_changed(true, window, cx);
                    if this.address_error.is_none() {
                        this.confirm(window, cx);
                    }
                }
                InputEvent::Blur => this.address_changed(true, window, cx),
                _ => {}
            }),
            // "db:5433" typed or pasted into Host: the port moves to its field.
            cx.subscribe_in(&inputs.host, window, |this, _, event: &InputEvent, window, cx| {
                if let InputEvent::Blur = event {
                    this.split_host(window, cx);
                }
            }),
            cx.subscribe_in(&tns, window, |this, _, event: &SelectEvent<Vec<TnsItem>>, _, cx| {
                let SelectEvent::Confirm(Some(name)) = event else { return };
                this.use_tns_alias(name.to_string(), cx);
            }),
        ];
        // Enter in any field is the step's default action; typing after a
        // failed connect clears the failure so the fix can be retried.
        let fields = [
            &inputs.name,
            &inputs.host,
            &inputs.database,
            &inputs.user,
            &inputs.password,
            &inputs.ssh_host,
            &inputs.ssh_port,
            &inputs.ssh_user,
            &inputs.ssh_key,
            &inputs.ssh_secret,
            &inputs.tls_ca,
            &inputs.tls_cert,
            &inputs.tls_key,
            &inputs.row_limit,
            &inputs.timeout,
            &inputs.pg_search_path,
            &inputs.pg_app_name,
            &inputs.session_sql,
            &inputs.my_charset,
            &inputs.my_collation,
            &inputs.my_time_zone,
            &inputs.my_sql_mode,
            &inputs.ora_wallet,
            &inputs.nls_date,
            &inputs.nls_timestamp,
            &inputs.nls_numeric,
            &inputs.group,
            &inputs.opens_in,
            &inputs.port,
        ];
        for field in fields {
            subscriptions.push(cx.subscribe_in(field, window, |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => this.confirm(window, cx),
                InputEvent::Change => this.on_field_changed(cx),
                _ => {}
            }));
        }
        // A connection string pasted into the empty form's Host, which has
        // the focus on New. After the loop above: an unreadable one's error
        // must outlast the field's own change.
        subscriptions.push(cx.subscribe_in(&inputs.host, window, |this, _, event: &InputEvent, window, cx| {
            if let InputEvent::Change = event {
                this.host_typed = true;
                this.host_pasted(window, cx);
            }
        }));
        // Clamped to 1–16 when the field loses focus.
        subscriptions.push(cx.subscribe_in(&inputs.sessions, window, |this, input, event: &InputEvent, window, cx| match event {
            InputEvent::Blur => {
                let text = Self::value(input, cx);
                let n = logic::parse_sessions(&text, this.profile.max_sessions);
                // Already normalized and unchanged: nothing to write, and a
                // connection result on show stays.
                if text.trim() == n.to_string() && n == this.profile.max_sessions {
                    return;
                }
                this.profile.max_sessions = n;
                input.update(cx, |s, cx| s.set_value(n.to_string(), window, cx));
                this.on_field_changed(cx);
            }
            InputEvent::Change => {
                // The stepper's − and + (and typing): kept when readable.
                if let Ok(n) = Self::value(input, cx).trim().parse::<u8>()
                    && jnana_db::MAX_SESSIONS_RANGE.contains(&n)
                {
                    this.profile.max_sessions = n;
                }
                this.on_field_changed(cx);
            }
            InputEvent::PressEnter { .. } => this.confirm(window, cx),
            _ => {}
        }));
        subscriptions.push(cx.subscribe_in(&inputs.jump, window, |this, _, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.add_jump(window, cx);
            }
        }));
        subscriptions.push(cx.subscribe_in(&inputs.pick_filter, window, |_, _, event: &InputEvent, _, cx| {
            if let InputEvent::Change = event {
                cx.notify();
            }
        }));

        // The header's chip says how the connection stands now.
        subscriptions.push(cx.observe(&connections, |_, _, cx| cx.notify()));

        // A secret asked for during a test signs in: the form keeps it.
        if let Some(asks) = crate::ssh_asks::SshAsks::try_global(cx) {
            subscriptions.push(cx.observe_in(&asks, window, |this: &mut Self, _, window, cx| this.take_ssh_secrets(window, cx)));
            // One that was never saved is forgotten with its form.
            asks.update(cx, |asks, _| asks.form_opened());
            cx.on_release(move |this: &mut Self, cx| asks.update(cx, |asks, _| asks.form_closed(this.profile.id))).detach();
        }

        let mut this = Self {
            kind: Kind::New,
            step: Step::Form,
            origin: Origin::Manual,
            profile: ConnectionProfile::new(Engine::Postgres),
            find,
            finding: false,
            address_error: None,
            address_len: 0,
            address_unread: false,
            host_len: 0,
            host_typed: false,
            stopped: None,
            find_focus: cx.focus_handle(),
            inputs,
            recent,
            group_list,
            schema_list,
            preset_group: None,
            tns,
            tns_aliases,
            reconnect_chosen: false,
            page: Page::Connection,
            env_chosen: false,
            ssh_on: false,
            ssh_kind: SshKind::Agent,
            jumps: Vec::new(),
            adding_jump: false,
            tunnel: tunnel::TunnelTest::default(),
            attempt: Attempt::Idle,
            log_hidden: false,
            field_error: None,
            advanced_error: None,
            held: None,
            connected: None,
            databases: Loading::Idle,
            schemas: Loading::Idle,
            picked_db: None,
            picked_schema: None,
            pending_focus: Some(Focus::Host),
            pending_finish: false,
            name_placeholder_shown: String::new(),
            cancel_focus: cx.focus_handle(),
            focus_handle: cx.focus_handle(),
            copied_at: None,
            tasks: Vec::new(),
            meta_slot: jnana_db::MetaSlot::new(),
            _subscriptions: subscriptions,
        };
        match mode {
            Mode::New => this.enter(entry, window, cx),
            Mode::Edit(id, section) => {
                let profile = connections.read(cx).profile(id).cloned();
                if let Some(profile) = profile {
                    let open = connections.read(cx).status(id) != crate::ConnStatus::Idle;
                    this.kind = Kind::Edit { original: profile.clone(), open };
                    this.origin = Origin::Existing;
                    this.fill(&profile, window, cx);
                    // Opens in lists the schemas an open connection knows.
                    if cx.has_global::<crate::catalog::GlobalCatalog>() {
                        let names = crate::SchemaCatalog::global(cx).read(cx).schema_names(id, cx);
                        let offer = names
                            .into_iter()
                            .map(|(n, count)| (n.to_string(), if count == 1 { "1 table".to_string() } else { format!("{count} tables") }))
                            .collect();
                        this.offer_schemas(offer, cx);
                    }
                    // An open connection lists its schemas from the server
                    // even before the sidebar has loaded its catalog.
                    this.list_session_schemas(id, &profile, cx);
                    this.step = Step::Form;
                    if let Some(section) = section.filter(|s| *s != Section::Password) {
                        this.page = Page::of(this.section_key(section));
                    }
                    this.pending_focus = Some(match section {
                        Some(Section::Ssh) => Focus::SshHost,
                        Some(Section::Password) => Focus::Password,
                        _ => Focus::Host,
                    });
                } else {
                    this.enter(Entry::BLANK, window, cx);
                }
            }
            Mode::Duplicate(id) => {
                let profile = connections.read(cx).profile(id).cloned();
                match profile {
                    Some(profile) => this.duplicate_of(profile, None, window, cx),
                    None => this.enter(Entry::BLANK, window, cx),
                }
            }
        }
        this
    }

    fn section_key(&self, section: Section) -> SectionKey {
        match (section, self.profile.engine) {
            (Section::Ssh, _) => SectionKey::Ssh,
            (Section::Tls, _) => SectionKey::Tls,
            (Section::Safety, _) => SectionKey::Safety,
            (Section::Connections, _) => SectionKey::Connections,
            (Section::Engine, Engine::Postgres) => SectionKey::PgSettings,
            (Section::Engine, Engine::MySql) => SectionKey::MyCharset,
            (Section::Engine, Engine::Oracle) => SectionKey::OraWallet,
            (Section::SessionSql, _) => SectionKey::SessionSql,
            (Section::PasswordSource, _) => SectionKey::PasswordSource,
            // The Connection page itself: the caller never asks for its key.
            (Section::Password, _) => SectionKey::PasswordSource,
        }
    }

    fn duplicate_of(&mut self, source: ConnectionProfile, from_edit: Option<Uuid>, window: &mut Window, cx: &mut Context<Self>) {
        let mut copy = source.clone();
        copy.id = Uuid::new_v4();
        let taken: Vec<String> = ProfileStore::try_global(cx).map(|s| s.read(cx).profiles().iter().map(|p| p.display_name()).collect()).unwrap_or_default();
        copy.name = twin::copy_name(&source.display_name(), &taken);
        copy.password.clear();
        if let Some(ssh) = &mut copy.ssh {
            ssh.secret.clear();
            for hop in &mut ssh.jumps {
                hop.secret.clear();
            }
        }
        self.kind = Kind::Duplicate { source: source.display_name(), source_id: source.id, from_edit };
        self.page = Page::Connection;
        self.origin = Origin::Existing;
        self.fill(&copy, window, cx);
        self.step = Step::Form;
        self.attempt = Attempt::Idle;
        self.pending_focus = Some(Focus::Host);
        cx.notify();
    }

    /// Fills the New form from `entry`.
    pub(crate) fn enter(&mut self, entry: Entry, window: &mut Window, cx: &mut Context<Self>) {
        self.attempt = Attempt::Idle;
        self.field_error = None;
        self.address_error = None;
        self.address_unread = false;
        self.finding = false;
        self.page = Page::Connection;
        self.env_chosen = false;
        match entry {
            Entry::Engine(engine) => {
                let mut profile = ConnectionProfile::new(engine);
                profile.id = self.profile.id;
                profile.host.clear();
                profile.database.clear();
                profile.user.clear();
                self.origin = Origin::Manual;
                self.fill(&profile, window, cx);
                // Empty: the default shows as the placeholder.
                self.inputs.port.update(cx, |s, cx| s.set_value("", window, cx));
                self.step = Step::Form;
                self.pending_focus = Some(Focus::Host);
                self.start_on_alias(window, cx);
                // With the alias picker there is no Host to type in.
                if matches!(self.profile.engine_settings.oracle.connect_by, OracleConnectBy::Tns(_)) && engine == Engine::Oracle {
                    self.pending_focus = Some(Focus::Password);
                }
            }
            Entry::Pasted(parsed) => {
                let mut profile = ConnectionProfile::new(parsed.engine);
                profile.id = self.profile.id;
                parsed.apply_to(&mut profile);
                self.origin = Origin::Paste;
                self.fill(&profile, window, cx);
                self.step = Step::Form;
                self.pending_focus = Some(if parsed.password.is_empty() { Focus::Password } else { Focus::Host });
            }
            Entry::Local(found) => {
                let mut profile = ConnectionProfile::new(found.engine);
                profile.id = self.profile.id;
                profile.host = found.host.clone();
                profile.port = found.port;
                profile.database = found.database.clone().unwrap_or_else(|| match found.engine {
                    Engine::MySql => String::new(),
                    e => e.default_database().to_string(),
                });
                if let Some(user) = &found.user {
                    profile.user = user.clone();
                }
                profile.tls_mode = TlsMode::default_for(found.engine);
                self.origin = Origin::Local(match &found.version {
                    Some(v) => format!("{} {v}", found.product),
                    None => found.product.clone(),
                });
                self.fill(&profile, window, cx);
                self.step = Step::Form;
                self.pending_focus = Some(Focus::Password);
            }
        }
        self.follow_host(cx);
        cx.notify();
    }

    fn on_find_event(&mut self, event: FindEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            FindEvent::Picked(found) => self.fill_from_found(found, window, cx),
            FindEvent::Close => self.close_find(cx),
        }
    }

    /// "Look for databases…": the scan in the form's place.
    pub(crate) fn open_find(&mut self, cx: &mut Context<Self>) {
        self.cancel_connect(cx);
        self.finding = true;
        self.find.update(cx, |find, cx| find.scan(cx));
        self.pending_focus = Some(Focus::Find);
        cx.notify();
    }

    pub(crate) fn close_find(&mut self, cx: &mut Context<Self>) {
        self.finding = false;
        self.pending_focus = Some(Focus::FindButton);
        cx.notify();
    }

    /// A found database fills the connection's fields; the name, group and
    /// the rest the user set stay.
    fn fill_from_found(&mut self, found: Found, window: &mut Window, cx: &mut Context<Self>) {
        let name = Self::value(&self.inputs.name, cx);
        let group = self.inputs.group.read(cx).value().to_string();
        self.enter(Entry::Local(found), window, cx);
        self.inputs.name.update(cx, |s, cx| s.set_value(name, window, cx));
        self.inputs.group.update(cx, |s, cx| s.set_value(group, window, cx));
        self.on_field_changed(cx);
    }

    /// Another engine: what was typed stays; the defaults follow.
    pub(crate) fn set_engine(&mut self, engine: Engine, window: &mut Window, cx: &mut Context<Self>) {
        let old = self.profile.engine;
        if engine == old {
            return;
        }
        // A TLS mode left at its default follows the engine; a chosen one stays.
        if self.profile.tls_mode == TlsMode::default_for(old) {
            self.profile.tls_mode = TlsMode::default_for(engine);
        }
        self.profile.engine = engine;
        self.set_placeholders(engine, window, cx);
        self.start_on_alias(window, cx);
        self.on_field_changed(cx);
    }

    /// A new Oracle connection with no server typed yet starts on the alias
    /// picker when `tnsnames.ora` has aliases. A pasted or found address is
    /// written after this and keeps what it says.
    fn start_on_alias(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = [&self.inputs.host, &self.inputs.database].iter().any(|i| !Self::value(i, cx).is_empty());
        if !matches!(self.kind, Kind::New) || self.profile.engine != Engine::Oracle || typed {
            return;
        }
        let Some(first) = self.tns_aliases.first().cloned() else { return };
        self.apply_alias(&first);
        self.profile.engine_settings.oracle.connect_by = OracleConnectBy::Tns(first.name);
        self.tns.update(cx, |s, cx| s.set_selected_index(Some(gpui_kit::component::IndexPath::new(0)), window, cx));
    }

    fn set_placeholders(&mut self, engine: Engine, window: &mut Window, cx: &mut Context<Self>) {
        let database = if engine == Engine::Oracle { "FREEPDB1" } else { "Choose after connecting" };
        let i = &self.inputs;
        i.user.update(cx, |s, cx| s.set_placeholder(engine.default_user(), window, cx));
        i.database.update(cx, |s, cx| s.set_placeholder(database, window, cx));
        i.port.update(cx, |s, cx| s.set_placeholder(engine.default_port().to_string(), window, cx));
    }

    /// "db:5433" in Host: the port goes to the Port field.
    fn split_host(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = Self::value(&self.inputs.host, cx);
        // A string in Host is not a host with a port; it stays as typed.
        if typed.contains("://") {
            return;
        }
        if let Ok((host, Some(port))) = logic::split_host_port(&typed) {
            self.inputs.host.update(cx, |s, cx| s.set_value(host, window, cx));
            self.inputs.port.update(cx, |s, cx| s.set_value(port.to_string(), window, cx));
            self.on_field_changed(cx);
        }
    }

    /// A whole connection string pasted into the empty New form's Host reads
    /// as one pasted into the Address line. One typed there stays as typed
    /// (masked if it could hold a password).
    fn host_pasted(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = Self::value(&self.inputs.host, cx);
        let before = std::mem::replace(&mut self.host_len, text.chars().count());
        // A string, not a host or a part of one: it may hold a password.
        if text.contains("://") && logic::may_hold_secret(&text) {
            self.inputs.host.update(cx, |s, cx| s.set_masked(true, window, cx));
        } else if text.is_empty() {
            // set_value clears the undo history, so the mask can come off.
            self.inputs.host.update(cx, |s, cx| {
                s.set_value("", window, cx);
                s.set_masked(false, window, cx);
            });
        }
        if !logic::is_paste(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), &text, before) {
            return;
        }
        let i = &self.inputs;
        let empty = [&i.database, &i.user, &i.password].iter().all(|f| f.read(cx).value().is_empty());
        // A host has no space and no "/": such text is a string, not a host.
        let a_string = text.contains("://") || text.starts_with("jdbc:") || text.contains('/') || text.contains(char::is_whitespace);
        if !matches!(self.kind, Kind::New) || !empty || !a_string {
            return;
        }
        match core_api::connection_string(&text) {
            Ok(parsed) => self.apply_parsed(parsed, window, cx),
            // Unreadable and it could hold a password: into the Address line,
            // where it is masked, with why.
            Err(why) if logic::may_hold_secret(&text) => {
                self.inputs.host.update(cx, |s, cx| {
                    s.set_value("", window, cx);
                    s.set_masked(false, window, cx);
                });
                self.host_len = 0;
                self.hold_unread(&text, why, window, cx);
            }
            Err(_) => {}
        }
    }

    /// Brings the fields up to what was typed: a "host:port" in Host is split,
    /// and a line typed and not yet read is read; `false` when that line can't
    /// be read, its reason shown. Whatever leaves a field or acts on the fields
    /// calls this first: the Blur alone is not enough (an input gets none while
    /// its window isn't active, and a button or a page takes no focus).
    pub(crate) fn settle_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // Before the line: a field's change clears the line's reason.
        if std::mem::take(&mut self.host_typed) {
            self.split_host(window, cx);
        }
        if self.address_unread {
            self.address_changed(true, window, cx);
        }
        self.address_error.is_none()
    }

    /// The Address line changed (`settled`: Enter, or the focus left it). A
    /// paste is read at once; what is typed is read only when settled, so
    /// nothing is rewritten under the caret. A string that reads fills the
    /// fields; one that doesn't says why and changes nothing. While the line
    /// could hold a password it is masked: the kit then draws dots, keeps the
    /// value out of the accessibility tree and refuses to copy it.
    fn address_changed(&mut self, settled: bool, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.kind, Kind::Edit { .. }) {
            return;
        }
        let text = self.inputs.address.read(cx).value().to_string();
        let before = std::mem::replace(&mut self.address_len, text.chars().count());
        if text.is_empty() {
            self.address_error = None;
            self.write_address(String::new(), window, cx);
            cx.notify();
            return;
        }
        // What the fields already say (the line as Jnana wrote it, its
        // password already dots).
        if text == self.address_preview(cx) {
            self.address_unread = false;
            self.address_error = None;
            cx.notify();
            return;
        }
        // Never unmasked here: undo could bring a removed password back. Only
        // a rewrite, which clears the undo history, takes the mask off.
        if logic::may_hold_secret(&text) {
            self.inputs.address.update(cx, |s, cx| s.set_masked(true, window, cx));
        }
        let pasted = logic::is_paste(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), &text, before);
        // Until it is read, nothing rewrites the line (a redraw can come
        // before the Blur that reads it).
        self.address_unread = !settled && !pasted;
        if self.address_unread {
            self.address_error = None;
            cx.notify();
            return;
        }
        match core_api::connection_string(&text) {
            Ok(parsed) => {
                self.apply_parsed(parsed, window, cx);
                self.write_address(self.address_preview(cx), window, cx);
            }
            Err(why) => {
                self.address_error = Some(logic::safe_reason(&text, why));
                self.leave_log();
                cx.notify();
            }
        }
    }

    /// Writes a line that holds no password, and shows it.
    fn write_address(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.address_len = text.chars().count();
        self.address_unread = false;
        self.inputs.address.update(cx, |s, cx| {
            s.set_value(text, window, cx);
            s.set_masked(false, window, cx);
        });
    }

    /// Puts a string that couldn't be read in the line, masked if it could
    /// hold a password, with why.
    fn hold_unread(&mut self, text: &str, why: String, window: &mut Window, cx: &mut Context<Self>) {
        self.write_address(text.to_string(), window, cx);
        if logic::may_hold_secret(text) {
            self.inputs.address.update(cx, |s, cx| s.set_masked(true, window, cx));
        }
        self.address_error = Some(logic::safe_reason(text, why));
        // Its reason stands where the steps of an earlier try would.
        self.leave_log();
        cx.notify();
    }

    /// Back to the fields: a finished try's steps go, as the user goes on.
    fn leave_log(&mut self) {
        self.stopped = None;
        if matches!(self.attempt, Attempt::Failed { .. } | Attempt::Tested { .. }) {
            self.attempt = Attempt::Idle;
        }
    }

    /// The line as the fields say it: empty until the server is named.
    pub(crate) fn address_preview(&self, cx: &App) -> String {
        let p = self.preview_profile(cx);
        let tns = p.engine == Engine::Oracle && matches!(p.engine_settings.oracle.connect_by, OracleConnectBy::Tns(_));
        if !tns && self.inputs.host.read(cx).value().trim().is_empty() {
            return String::new();
        }
        logic::preview(&p)
    }

    /// Writes a read string into the fields. A masked password keeps the one
    /// typed; a string without one leaves none.
    fn apply_parsed(&mut self, parsed: core_api::ParsedConnection, window: &mut Window, cx: &mut Context<Self>) {
        self.set_engine(parsed.engine, window, cx);
        self.profile.tls_mode = parsed.tls_mode;
        if parsed.engine == Engine::Oracle {
            self.profile.engine_settings.oracle.connect_by = parsed.oracle_connect_by.clone();
        }
        let set = |state: &Entity<InputState>, value: String, window: &mut Window, cx: &mut Context<Self>| {
            state.update(cx, |s, cx| s.set_value(value, window, cx));
        };
        set(&self.inputs.host, parsed.host.clone(), window, cx);
        self.inputs.host.update(cx, |s, cx| s.set_masked(false, window, cx));
        self.host_len = parsed.host.chars().count();
        set(&self.inputs.port, parsed.port.to_string(), window, cx);
        set(&self.inputs.database, parsed.database.clone(), window, cx);
        set(&self.inputs.user, parsed.user.clone(), window, cx);
        if parsed.password != logic::MASK {
            set(&self.inputs.password, parsed.password.clone(), window, cx);
        }
        self.origin = Origin::Paste;
        self.on_field_changed(cx);
    }

    /// Writes a profile into the form.
    pub(crate) fn fill(&mut self, p: &ConnectionProfile, window: &mut Window, cx: &mut Context<Self>) {
        let set = |state: &Entity<InputState>, value: String, window: &mut Window, cx: &mut Context<Self>| {
            state.update(cx, |s, cx| s.set_value(value, window, cx));
        };
        let i = &self.inputs;
        set(&i.name, p.name.clone(), window, cx);
        set(&i.host, p.host.clone(), window, cx);
        i.host.update(cx, |s, cx| s.set_masked(false, window, cx));
        self.host_len = p.host.chars().count();
        set(&i.database, p.database.clone(), window, cx);
        set(&i.user, p.user.clone(), window, cx);
        // A saved connection's password is never put in the field: its dots
        // are the placeholder, and typing replaces it.
        let saved = matches!(self.kind, Kind::Edit { .. }) && !p.password.is_empty();
        set(&i.password, if saved { String::new() } else { p.password.clone() }, window, cx);
        i.password.update(cx, |s, cx| s.set_masked(true, window, cx));
        set(&i.port, p.port.to_string(), window, cx);
        let ssh = p.ssh.clone();
        set(&i.ssh_host, ssh.as_ref().map(|s| s.host.clone()).unwrap_or_default(), window, cx);
        // Empty (the placeholder says 22) unless the person set it, or it is another.
        let port = ssh.as_ref().filter(|s| s.port != 22 || s.port_given == Some(true)).map(|s| s.port.to_string());
        set(&i.ssh_port, port.unwrap_or_default(), window, cx);
        set(&i.ssh_user, ssh.as_ref().map(|s| s.user.clone()).unwrap_or_default(), window, cx);
        let key = match ssh.as_ref().map(|s| &s.auth) {
            Some(SshAuth::KeyFile(path)) => core_api::tilde(path),
            _ => String::new(),
        };
        set(&i.ssh_key, key, window, cx);
        set(&i.ssh_secret, ssh.as_ref().map(|s| s.secret.clone()).unwrap_or_default(), window, cx);
        let path = |p: &Option<std::path::PathBuf>| p.as_ref().map(|p| core_api::tilde(p)).unwrap_or_default();
        set(&i.tls_ca, path(&p.ca_cert), window, cx);
        set(&i.tls_cert, path(&p.client_cert), window, cx);
        set(&i.tls_key, path(&p.client_key), window, cx);
        set(&i.row_limit, p.row_limit.map(logic::thousands).unwrap_or_default(), window, cx);
        set(&i.sessions, jnana_db::clamp_sessions(p.max_sessions).to_string(), window, cx);
        set(&i.timeout, p.statement_timeout.map(logic::timeout_label).unwrap_or_default(), window, cx);
        let es = &p.engine_settings;
        set(&i.pg_search_path, es.postgres.search_path.clone(), window, cx);
        set(&i.pg_app_name, es.postgres.application_name.clone(), window, cx);
        set(&i.session_sql, p.session_sql.clone(), window, cx);
        set(&i.my_charset, es.mysql.charset.clone(), window, cx);
        set(&i.my_collation, es.mysql.collation.clone(), window, cx);
        set(&i.my_time_zone, es.mysql.time_zone.clone(), window, cx);
        set(&i.my_sql_mode, es.mysql.sql_mode.clone(), window, cx);
        set(&i.ora_wallet, path(&es.oracle.wallet), window, cx);
        let nls = |key: &str| es.oracle.nls.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.clone()).unwrap_or_default();
        set(&i.nls_date, nls(NLS_KEYS[0]), window, cx);
        set(&i.nls_timestamp, nls(NLS_KEYS[1]), window, cx);
        set(&i.nls_numeric, nls(NLS_KEYS[2]), window, cx);
        let group = p.group.clone().or_else(|| self.preset_group.clone().filter(|_| matches!(self.kind, Kind::New)));
        set(&i.group, group.as_deref().map(crate::group_label).unwrap_or_default(), window, cx);
        set(&i.opens_in, p.opens_in.clone().unwrap_or_default(), window, cx);
        let pass_placeholder = match &self.origin {
            _ if saved => "••••••••".to_string(),
            Origin::Paste if p.password.is_empty() => "Not in the string".to_string(),
            Origin::Local(_) => format!("Password for {}", if p.user.is_empty() { p.engine.default_user() } else { &p.user }),
            _ => String::new(),
        };
        i.password.update(cx, |s, cx| s.set_placeholder(pass_placeholder, window, cx));
        self.ssh_on = ssh.is_some();
        self.ssh_kind = match ssh.as_ref().map(|s| &s.auth) {
            Some(SshAuth::KeyFile(_)) => SshKind::KeyFile,
            Some(SshAuth::Password) => SshKind::Password,
            _ => SshKind::Agent,
        };
        self.jumps = ssh.map(|s| s.jumps).unwrap_or_default();
        self.set_placeholders(p.engine, window, cx);
        if let OracleConnectBy::Tns(alias) = &p.engine_settings.oracle.connect_by {
            let ix = self.tns_aliases.iter().position(|a| &a.name == alias);
            self.tns.update(cx, |s, cx| s.set_selected_index(ix.map(gpui_kit::component::IndexPath::new), window, cx));
        }
        self.profile = p.clone();
        cx.notify();
    }

    fn value(state: &Entity<InputState>, cx: &App) -> String {
        state.read(cx).value().trim().to_string()
    }

    fn path(state: &Entity<InputState>, cx: &App) -> Option<std::path::PathBuf> {
        let v = Self::value(state, cx);
        if v.is_empty() {
            return None;
        }
        Some(core_api::expand(&v))
    }

    /// The profile the form describes. `Err` names the field that can't be read.
    pub(crate) fn collect(&self, cx: &App) -> Result<ConnectionProfile, (Focus, String)> {
        let i = &self.inputs;
        let mut p = self.profile.clone();
        p.name = Self::value(&i.name, cx);
        let tns = matches!(p.engine_settings.oracle.connect_by, OracleConnectBy::Tns(_)) && p.engine == Engine::Oracle;
        if !tns {
            let typed = Self::value(&i.host, cx);
            // Never read (nor echoed in an error): it could hold a password.
            if typed.contains('@') || typed.contains("://") {
                return Err((Focus::Host, "That looks like a connection string. Paste it into Address.".into()));
            }
            let (host, port) = logic::split_host_port(&typed).map_err(|e| (Focus::Host, e))?;
            p.host = host;
            // "host:port" typed in Host wins over the Port field.
            let field = match port {
                Some(port) => Some(port),
                None => logic::parse_port(&Self::value(&i.port, cx)).map_err(|e| (Focus::Port, e))?,
            };
            p.port = field.unwrap_or(p.engine.default_port());
            p.database = Self::value(&i.database, cx);
        }
        p.user = Self::value(&i.user, cx);
        if p.user.is_empty() {
            p.user = p.engine.default_user().to_string();
        }
        p.password = i.password.read(cx).value().to_string();
        // Untouched in Edit: the saved one (it is never in the field).
        if p.password.is_empty()
            && let Kind::Edit { original, .. } = &self.kind
        {
            p.password = original.password.clone();
        }
        p.ssh = if self.ssh_on {
            let ssh_port = Self::value(&i.ssh_port, cx);
            // An empty field is "not set", apart from 22 typed. A profile
            // saved before that was kept, left as it was, stays as it was.
            let (port, port_given) = if ssh_port.is_empty() {
                let before = self.profile.ssh.as_ref().filter(|s| s.port == 22 && s.port_given != Some(true));
                (22, before.map_or(Some(false), |s| s.port_given))
            } else {
                (ssh_port.parse::<u16>().map_err(|_| (Focus::SshHost, format!("“{ssh_port}” isn’t an SSH port.")))?, Some(true))
            };
            let auth = match self.ssh_kind {
                SshKind::KeyFile => SshAuth::KeyFile(
                    Self::path(&i.ssh_key, cx).unwrap_or_else(|| std::path::PathBuf::from("~/.ssh/id_ed25519")),
                ),
                SshKind::Agent => SshAuth::Agent,
                SshKind::Password => SshAuth::Password,
            };
            Some(SshTunnel {
                host: Self::value(&i.ssh_host, cx),
                port,
                port_given,
                user: Self::value(&i.ssh_user, cx),
                auth,
                secret: i.ssh_secret.read(cx).value().to_string(),
                jumps: self.jumps.clone(),
            })
        } else {
            None
        };
        p.ca_cert = Self::path(&i.tls_ca, cx);
        p.client_cert = Self::path(&i.tls_cert, cx);
        p.client_key = Self::path(&i.tls_key, cx);
        p.row_limit = logic::parse_row_limit(&Self::value(&i.row_limit, cx)).map_err(|e| (Focus::RowLimit, e))?;
        p.max_sessions = logic::parse_sessions(&Self::value(&i.sessions, cx), p.max_sessions);
        p.statement_timeout = logic::parse_timeout(&Self::value(&i.timeout, cx)).map_err(|e| (Focus::Timeout, e))?;
        let es = &mut p.engine_settings;
        es.postgres.search_path = Self::value(&i.pg_search_path, cx);
        es.postgres.application_name = Self::value(&i.pg_app_name, cx);
        es.mysql.charset = Self::value(&i.my_charset, cx);
        es.mysql.collation = Self::value(&i.my_collation, cx);
        es.mysql.time_zone = Self::value(&i.my_time_zone, cx);
        es.mysql.sql_mode = Self::value(&i.my_sql_mode, cx);
        es.oracle.wallet = Self::path(&i.ora_wallet, cx);
        let mut nls: Vec<(String, String)> =
            es.oracle.nls.iter().filter(|(k, _)| !NLS_KEYS.iter().any(|n| n.eq_ignore_ascii_case(k))).cloned().collect();
        for (key, input) in NLS_KEYS.iter().zip([&i.nls_date, &i.nls_timestamp, &i.nls_numeric]) {
            let v = Self::value(input, cx);
            if !v.is_empty() {
                nls.push((key.to_string(), v));
            }
        }
        es.oracle.nls = nls;
        p.session_sql = i.session_sql.read(cx).value().trim().to_string();
        p.group = crate::normalize_group(&Self::value(&i.group, cx));
        p.opens_in = Some(Self::value(&i.opens_in, cx)).filter(|s| !s.is_empty() && p.engine != Engine::MySql);
        Ok(p)
    }

    /// The profile as far as it can be read, for the live preview.
    pub(crate) fn preview_profile(&self, cx: &App) -> ConnectionProfile {
        self.collect(cx).unwrap_or_else(|_| self.profile.clone())
    }

    /// Whether the form's four fields are all empty (paste anywhere fills it).
    pub(crate) fn form_is_empty(&self, cx: &App) -> bool {
        let i = &self.inputs;
        [&i.host, &i.database, &i.user, &i.password].iter().all(|f| f.read(cx).value().trim().is_empty())
    }

    fn on_field_changed(&mut self, cx: &mut Context<Self>) {
        self.field_error = None;
        self.advanced_error = None;
        self.address_error = None;
        self.leave_log();
        self.follow_host(cx);
        cx.notify();
    }

    /// A New connection's environment follows its host until the user
    /// chooses one ("Guessed from the host").
    fn follow_host(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.kind, Kind::New) || self.env_chosen || self.step != Step::Form {
            return;
        }
        let host = logic::split_host_port(&Self::value(&self.inputs.host, cx)).map(|(h, _)| h).unwrap_or_default();
        let host = if host.is_empty() { self.profile.host.clone() } else { host };
        let guess = logic::guess_environment(&host);
        if guess != self.profile.environment {
            self.apply_environment(guess);
        }
    }

    /// The name a New connection gets when its Name is left empty.
    pub(crate) fn name_placeholder(&self, cx: &App) -> String {
        logic::suggested_name(&self.preview_profile(cx))
    }

    /// Shows `page` at the right.
    pub(crate) fn show_page(&mut self, page: Page, cx: &mut Context<Self>) {
        self.page = page;
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // Choices that aren't text
    // -----------------------------------------------------------------------

    pub(crate) fn set_oracle_by(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.profile.engine_settings.oracle.connect_by = match ix {
            0 => OracleConnectBy::Service,
            1 => OracleConnectBy::Sid,
            _ => {
                let alias = self.tns_aliases.first().map(|a| a.name.clone()).unwrap_or_default();
                if let Some(a) = self.tns_aliases.first().cloned() {
                    self.apply_alias(&a);
                }
                OracleConnectBy::Tns(alias)
            }
        };
        self.leave_log();
        cx.notify();
    }

    fn apply_alias(&mut self, alias: &TnsAlias) {
        self.profile.host = alias.host.clone();
        self.profile.port = alias.port;
        self.profile.database = alias.service.clone().or(alias.sid.clone()).unwrap_or_default();
    }

    fn use_tns_alias(&mut self, name: String, cx: &mut Context<Self>) {
        if let Some(a) = self.tns_aliases.iter().find(|a| a.name == name).cloned() {
            self.apply_alias(&a);
        }
        self.profile.engine_settings.oracle.connect_by = OracleConnectBy::Tns(name);
        self.on_field_changed(cx);
    }

    pub(crate) fn set_oracle_as(&mut self, sysdba: bool, cx: &mut Context<Self>) {
        self.profile.engine_settings.oracle.connect_as = if sysdba { OracleConnectAs::Sysdba } else { OracleConnectAs::Normal };
        self.leave_log();
        cx.notify();
    }

    pub(crate) fn set_password_source(&mut self, source: PasswordSource, cx: &mut Context<Self>) {
        self.profile.password_source = source;
        self.leave_log();
        cx.notify();
    }

    /// The user's choice of environment.
    pub(crate) fn set_environment(&mut self, env: Option<Environment>, cx: &mut Context<Self>) {
        self.env_chosen = true;
        self.apply_environment(env);
        cx.notify();
    }

    fn apply_environment(&mut self, env: Option<Environment>) {
        // Board AC: the dialog never sets confirm_commits (the Autocommit
        // tick's); Production always confirms by itself.
        self.profile.environment = env;
        // Production starts on Manual reconnect, until the user chooses (D9).
        if !self.reconnect_chosen {
            self.profile.reconnect = jnana_db::ReconnectMode::default_for(env);
        }
    }

    /// The user's choice of reconnect mode, kept over the environment's default.
    pub(crate) fn set_reconnect(&mut self, mode: jnana_db::ReconnectMode) {
        self.profile.reconnect = mode;
        self.reconnect_chosen = true;
    }

    pub(crate) fn set_color(&mut self, color: Option<TabColor>, cx: &mut Context<Self>) {
        self.profile.color = color;
        cx.notify();
    }

    pub(crate) fn set_ssh_on(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.ssh_on = on;
        if on {
            self.pending_focus = Some(Focus::SshHost);
            if Self::value(&self.inputs.ssh_user, cx).is_empty() {
                let user = std::env::var("USER").unwrap_or_default();
                self.inputs.ssh_user.update(cx, |s, cx| s.set_value(user, window, cx));
            }
        }
        self.on_field_changed(cx);
    }

    pub(crate) fn add_jump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = Self::value(&self.inputs.jump, cx);
        if text.is_empty() {
            self.adding_jump = false;
            cx.notify();
            return;
        }
        let (user, hostport) = match text.split_once('@') {
            Some((u, h)) => (u.to_string(), h.to_string()),
            None => (Self::value(&self.inputs.ssh_user, cx), text.clone()),
        };
        let (host, port) = match logic::split_host_port(&hostport) {
            Ok(v) => v,
            Err(e) => {
                self.advanced_error = Some(e);
                cx.notify();
                return;
            }
        };
        let port_given = Some(port.is_some());
        self.jumps.push(SshHop { host, port: port.unwrap_or(22), port_given, user, auth: SshAuth::Agent, secret: String::new() });
        self.inputs.jump.update(cx, |s, cx| s.set_value("", window, cx));
        self.adding_jump = false;
        self.on_field_changed(cx);
    }

    pub(crate) fn remove_jump(&mut self, ix: usize, cx: &mut Context<Self>) {
        if ix < self.jumps.len() {
            self.jumps.remove(ix);
        }
        self.on_field_changed(cx);
    }

    /// Asks the system file picker for a path and writes it into `target`.
    pub(crate) fn choose_file(&mut self, target: Entity<InputState>, directories: bool, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: !directories,
            directories,
            multiple: false,
            prompt: Some("Choose".into()),
        });
        self.tasks.push(cx.spawn_in(window, async move |this, cx| {
            let Some(mut paths) = picked.await.ok().and_then(Result::ok).flatten() else { return };
            let Some(path) = paths.pop() else { return };
            _ = this.update_in(cx, |this, window, cx| {
                target.update(cx, |s, cx| s.set_value(core_api::tilde(&path), window, cx));
                this.on_field_changed(cx);
            });
        }));
    }

    // -----------------------------------------------------------------------
    // Keyboard and paste
    // -----------------------------------------------------------------------

    /// Enter: the step's default action.
    pub(crate) fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.step {
            Step::Form => {
                if self.attempt.is_running() || self.finding {
                    return;
                }
                // The string is read before anything acts on the fields.
                if !self.settle_typed(window, cx) {
                    return;
                }
                // New with the line "Already saved as …": ↵ is its primary,
                // Open {name}. With a try's steps in its place, ↵ connects,
                // which brings the line back and asks.
                if matches!(self.kind, Kind::New) && matches!(self.attempt, Attempt::Idle) && self.twin(cx).is_some() {
                    self.open_twin(window, cx);
                    return;
                }
                match self.kind {
                    Kind::Edit { .. } => self.save_edit(window, cx),
                    _ => self.connect(false, window, cx),
                }
            }
            Step::Pick => self.open_picked(window, cx),
        }
    }

    /// Esc: cancels a connect in progress, otherwise closes the dialog.
    /// Returns whether the dialog should close.
    pub(crate) fn escape(&mut self, _: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.attempt.is_running() {
            self.cancel_connect(cx);
            return false;
        }
        if self.finding {
            self.close_find(cx);
            return false;
        }
        self.drop_held();
        true
    }

    /// ⌘V where no field has focus: in the empty dialog, the string fills the form.
    pub(crate) fn paste(&mut self, _: &PasteConnectionString, window: &mut Window, cx: &mut Context<Self>) {
        let empty_form = self.step == Step::Form && matches!(self.kind, Kind::New) && !self.finding && self.form_is_empty(cx);
        if !empty_form {
            cx.propagate();
            return;
        }
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else { return };
        self.paste_text(&text, window, cx);
    }

    /// Reads `text` as a connection string and fills the form, or shows why not.
    pub(crate) fn paste_text(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        match core_api::connection_string(text) {
            Ok(parsed) => self.enter(Entry::Pasted(parsed), window, cx),
            // Into the Address line, with why; no field changes.
            Err(why) => self.hold_unread(text, why, window, cx),
        }
    }

    pub(crate) fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_connect(cx);
        match self.step {
            // Only a Duplicate made from Edit has somewhere to go back to.
            Step::Form => {
                if let Kind::Duplicate { from_edit: Some(id), .. } = &self.kind {
                    let id = *id;
                    if let Some(profile) = ConnectionRegistry::global(cx).read(cx).profile(id).cloned() {
                        let open = ConnectionRegistry::global(cx).read(cx).status(id) != crate::ConnStatus::Idle;
                        self.kind = Kind::Edit { original: profile.clone(), open };
                        self.fill(&profile, window, cx);
                        self.pending_focus = Some(Focus::Host);
                    }
                }
            }
            Step::Pick => {
                self.drop_held();
                self.step = Step::Form;
                self.attempt = Attempt::Idle;
                self.pending_focus = Some(Focus::Host);
            }
        }
        cx.notify();
    }

    // -----------------------------------------------------------------------
    // Connect
    // -----------------------------------------------------------------------

    /// Connects, step by step. `test_only` keeps the form open and closes the
    /// session afterwards; otherwise success moves on to Save.
    pub(crate) fn connect(&mut self, test_only: bool, window: &mut Window, cx: &mut Context<Self>) {
        // A line that can't be read says why, in place of anything else.
        if !self.settle_typed(window, cx) {
            return;
        }
        // A connect that would save a second copy of a saved connection is
        // never silent, whatever asked for it (a fix's retry too): the band
        // asks "Already saved as …" instead, and Save anyway is the yes.
        if !test_only && matches!(self.kind, Kind::New) && self.twin(cx).is_some() {
            self.attempt = Attempt::Idle;
            self.field_error = None;
            cx.notify();
            return;
        }
        let profile = match self.collect(cx) {
            Ok(p) => p,
            Err(e) => {
                self.pending_focus = Some(e.0);
                self.field_error = Some(e);
                self.leave_log();
                cx.notify();
                return;
            }
        };
        let tns = matches!(profile.engine_settings.oracle.connect_by, OracleConnectBy::Tns(_)) && profile.engine == Engine::Oracle;
        if profile.host.is_empty() && !tns {
            self.leave_log();
            self.field_error = Some((Focus::Host, "Enter the server’s host name or address.".into()));
            self.pending_focus = Some(Focus::Host);
            cx.notify();
            return;
        }
        self.drop_held();
        jnana_db::send_again(&profile);
        let rows = core_api::stages(&profile).into_iter().map(|stage| Row { stage, state: None }).collect();
        self.attempt = Attempt::Running { rows, test_only, started: Instant::now() };
        self.log_hidden = false;
        self.stopped = None;
        self.page = Page::Connection;
        self.finding = false;
        self.field_error = None;
        self.pending_focus = Some(Focus::Cancel);
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<(Stage, StageState)>();
        let log = StatementLog::global(cx).read(cx).activity().clone();
        let started = std::time::Instant::now();
        // The user pressed Test or Connect: an SSH tunnel may ask them.
        crate::ssh_asks::pressed(profile.id, cx);
        let fut = jnana_ui::on_tokio_stoppable(
            cx,
            jnana_db::by_person(Connection::connect_staged(profile.clone(), log, move |stage, state| {
                let _ = tx.unbounded_send((stage, state));
            })),
        );
        self.tasks.clear();
        self.tasks.push(cx.spawn(async move |this, cx| {
            use futures::StreamExt as _;
            // The channel ends with the connect, so every step is in before
            // the outcome is read.
            while let Some((stage, state)) = rx.next().await {
                if this.update(cx, |this, cx| this.on_stage(stage, state, cx)).is_err() {
                    return;
                }
            }
            let result = fut.await;
            let elapsed = started.elapsed();
            _ = this.update(cx, |this, cx| this.finish_connect(profile, result, elapsed, cx));
        }));
        // The times of a connect under way move on.
        self.tasks.push(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(500)).await;
                let running = this.update(cx, |this, cx| {
                    cx.notify();
                    this.attempt.is_running()
                });
                if !matches!(running, Ok(true)) {
                    return;
                }
            }
        }));
        cx.notify();
    }

    /// A step reported by the connect under way.
    pub(crate) fn on_stage(&mut self, stage: Stage, state: StageState, cx: &mut Context<Self>) {
        let Attempt::Running { rows, .. } = &mut self.attempt else { return };
        match rows.iter_mut().find(|r| r.stage == stage) {
            Some(row) => row.state = Some(state.into()),
            // A step the plan didn't name: after the last one heard from.
            None => {
                let at = rows.iter().rposition(|r| r.state.is_some()).map_or(0, |i| i + 1);
                rows.insert(at, Row { stage, state: Some(state.into()) });
            }
        }
        cx.notify();
    }

    pub(crate) fn finish_connect(
        &mut self,
        profile: ConnectionProfile,
        result: Result<Arc<Connection>, ConnectError>,
        elapsed: Duration,
        cx: &mut Context<Self>,
    ) {
        let Attempt::Running { rows, test_only, .. } = std::mem::replace(&mut self.attempt, Attempt::Idle) else {
            // Cancelled meanwhile: a session that opened anyway is closed.
            if let Ok(conn) = result {
                close(conn, cx);
            }
            return;
        };
        match result {
            Ok(conn) => {
                let summary = format!("Connected · {} · {}", conn.info.version, jnana_db::fmt::duration(elapsed));
                let mut rows = rows;
                // Planned rows the connect never reported weren't part of it.
                rows.retain(|r| r.state.is_some());
                let server = conn.info.version.clone();
                self.attempt = Attempt::Tested { rows, server, took: elapsed, profile: profile.clone() };
                if test_only {
                    close(conn, cx);
                } else {
                    self.held = Some(conn);
                    self.connected = Some(summary);
                    self.saved_after_connect(profile, cx);
                }
            }
            Err(error) => {
                let error = error.without_secrets(&profile);
                let copy = logic::error_copy(&error, &profile);
                let mut rows = rows;
                let failed_at = match rows.iter().position(|r| r.stage == error.stage) {
                    Some(ix) => ix,
                    None => {
                        let at = rows.iter().rposition(|r| r.state.is_some()).map_or(0, |i| i + 1);
                        rows.insert(at, Row { stage: error.stage.clone(), state: None });
                        at
                    }
                };
                for (ix, row) in rows.iter_mut().enumerate() {
                    if ix == failed_at {
                        let took = match &row.state {
                            Some(RowState::Failed { took, .. }) => *took,
                            Some(RowState::Running(since, _)) => since.elapsed(),
                            _ => Duration::ZERO,
                        };
                        row.state = Some(RowState::Failed { took, detail: copy.detail.clone() });
                    } else if ix > failed_at && !matches!(row.state, Some(RowState::Done { .. } | RowState::Off)) {
                        row.state = Some(RowState::Skipped);
                    }
                }
                // Planned rows before the failure that were never reported weren't part of it.
                let mut ix = 0;
                rows.retain(|r| {
                    let keep = ix >= failed_at || r.state.is_some();
                    ix += 1;
                    keep
                });
                self.pending_focus = Some(match copy.place {
                    logic::ErrorPlace::Host => Focus::Host,
                    logic::ErrorPlace::Password => Focus::Password,
                    logic::ErrorPlace::Database => Focus::Database,
                    logic::ErrorPlace::Checklist => Focus::Host,
                });
                self.attempt = Attempt::Failed { rows, error, copy, profile, test_only, took: elapsed };
            }
        }
        cx.notify();
    }

    /// Stops the connect under way; the footer says where it was.
    pub(crate) fn cancel_connect(&mut self, cx: &mut Context<Self>) {
        if let Attempt::Running { rows, started, .. } = &self.attempt {
            // The step under way, or the next one when none has said so yet.
            let at = rows.iter().find(|r| matches!(r.state, Some(RowState::Running(..)))).or_else(|| rows.iter().find(|r| r.state.is_none()));
            let at = at.map(|r| format!(" at {}", r.stage.label(self.profile.engine))).unwrap_or_default();
            self.stopped = Some(format!("Stopped{at}, after {}", jnana_db::fmt::duration(started.elapsed())));
            self.tasks.clear();
            self.attempt = Attempt::Idle;
            self.pending_focus = Some(Focus::Host);
            cx.notify();
        }
    }

    /// Applies the failed step's fix and connects again. "Edit SSH…" only
    /// opens the page: the steps stay until something is changed.
    pub(crate) fn apply_fix(&mut self, fix: LogFix, window: &mut Window, cx: &mut Context<Self>) {
        match fix {
            LogFix::Core(Fix::UsePort(port)) => {
                let host = Self::value(&self.inputs.host, cx);
                let host = logic::split_host_port(&host).map(|(h, _)| h).unwrap_or(host);
                self.inputs.host.update(cx, |s, cx| s.set_value(host, window, cx));
                self.inputs.port.update(cx, |s, cx| s.set_value(port.to_string(), window, cx));
            }
            LogFix::Core(Fix::EnableTls) => {
                if !self.profile.tls_mode.requires_tls() {
                    self.profile.tls_mode = TlsMode::Require;
                }
            }
            LogFix::Core(Fix::EditSsh) => {
                self.page = Page::Ssh;
                self.pending_focus = Some(Focus::SshHost);
                cx.notify();
                return;
            }
            LogFix::Retry => {}
            LogFix::NoDatabase => self.inputs.database.update(cx, |s, cx| s.set_value("", window, cx)),
        }
        // "… and retry" repeats what was asked: a test stays a test.
        let test_only = !matches!(self.attempt, Attempt::Failed { test_only: false, .. }) || matches!(self.kind, Kind::Edit { .. });
        self.connect(test_only, window, cx);
    }

    /// The connection, how it ended, and every step with its time.
    pub(crate) fn copy_details(&mut self, cx: &mut Context<Self>) {
        let (mut text, rows, engine) = match &self.attempt {
            Attempt::Failed { error, profile, rows, took, .. } => {
                let text = format!("{}Failed after {}\n", logic::error_details(error, profile), jnana_db::fmt::duration(*took));
                (text, rows, profile.engine)
            }
            Attempt::Tested { rows, server, took, profile } => {
                let text = format!("{}Connected: {server}, {} in all\n", jnana_db::connection_report(profile), jnana_db::fmt::duration(*took));
                (text, rows, profile.engine)
            }
            _ => return,
        };
        text.push_str("\nStages:");
        for row in rows {
            text.push('\n');
            text.push_str(&log::step_line(row, engine));
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.copied_at = Some(Instant::now());
        cx.notify();
    }

    pub(crate) fn copy_connection_string(&mut self, cx: &mut Context<Self>) {
        let p = self.preview_profile(cx);
        cx.write_to_clipboard(ClipboardItem::new_string(logic::copy_string(&p)));
    }

    fn drop_held(&mut self) {
        if let Some(conn) = self.held.take() {
            jnana_db::spawn(async move { conn.close().await });
        }
    }

    // -----------------------------------------------------------------------
    // Save and pick
    // -----------------------------------------------------------------------

    /// Connect succeeded: the connection is saved under its name (the
    /// suggested one when Name is empty), then opens, or first asks where
    /// (phase 11: no separate Save step).
    pub(crate) fn saved_after_connect(&mut self, mut profile: ConnectionProfile, cx: &mut Context<Self>) {
        if profile.name.trim().is_empty() {
            profile.name = logic::suggested_name(&profile);
        }
        keep_stored_tick(&mut profile, cx);
        self.profile = profile.clone();
        self.record_twin(&profile, cx);
        ProfileStore::global(cx).update(cx, |s, cx| {
            s.save(profile.clone(), cx);
            s.note_recent_host(&profile);
        });
        self.step = Step::Pick;
        self.pending_focus = Some(Focus::PickFilter);
        if self.needs_pick() {
            self.load_databases(cx);
        } else {
            self.pending_finish = true;
        }
        cx.notify();
    }

    /// Whether the user must choose the database before the first tab opens.
    fn needs_pick(&self) -> bool {
        self.held.is_some() && self.profile.engine != Engine::Oracle && self.profile.database.trim().is_empty()
    }

    fn load_databases(&mut self, cx: &mut Context<Self>) {
        let Some(conn) = self.held.clone() else { return };
        self.databases = Loading::Busy;
        let slot = self.meta_slot;
        let fut = async move { core_api::list_databases(&conn, slot).await };
        self.tasks.push(cx.spawn(async move |this, cx| {
            let result = fut.await;
            _ = this.update(cx, |this, cx| {
                match result {
                    Ok(list) => {
                        let first = list.iter().find(|d| d.current).or(list.first()).map(|d| d.name.clone());
                        this.databases = Loading::Ready(list);
                        if let Some(db) = first {
                            this.pick_database(db, cx);
                        }
                    }
                    Err(e) => this.databases = Loading::Failed(e),
                }
                cx.notify();
            });
        }));
    }

    pub(crate) fn pick_database(&mut self, db: String, cx: &mut Context<Self>) {
        self.picked_db = Some(db.clone());
        self.picked_schema = None;
        if self.profile.engine != Engine::Postgres {
            cx.notify();
            return;
        }
        let Some(conn) = self.held.clone() else { return };
        self.schemas = Loading::Busy;
        let slot = self.meta_slot;
        let asked = db.clone();
        let fut = async move { core_api::list_schemas(&conn, &db, slot).await };
        self.tasks.push(cx.spawn(async move |this, cx| {
            let result = fut.await;
            _ = this.update(cx, |this, cx| {
                // Another database was picked meanwhile: its list is the one shown.
                if this.picked_db.as_deref() != Some(asked.as_str()) {
                    return;
                }
                match result {
                    Ok(list) => {
                        let first = list.iter().find(|s| s.current).or(list.iter().find(|s| s.name == "public")).or(list.first()).map(|s| s.name.clone());
                        this.picked_schema = first;
                        this.offer_schemas(list.iter().map(|s| (s.name.clone(), s.meta.clone())).collect(), cx);
                        this.schemas = Loading::Ready(list);
                    }
                    Err(e) => this.schemas = Loading::Failed(e),
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Opens in, while editing an open connection: the schemas its live
    /// session lists. Free typing stays; a failure keeps what is offered.
    fn list_session_schemas(&mut self, id: Uuid, profile: &ConnectionProfile, cx: &mut Context<Self>) {
        if profile.engine == Engine::MySql {
            return;
        }
        let Some(conn) = ConnectionRegistry::global(cx).read(cx).connection(id) else { return };
        let db = profile.database.clone();
        let slot = self.meta_slot;
        let fut = async move { core_api::list_schemas(&conn, &db, slot).await };
        self.tasks.push(cx.spawn(async move |this, cx| {
            let Ok(list) = fut.await else { return };
            if list.is_empty() {
                return;
            }
            _ = this.update(cx, |this, cx| {
                this.offer_schemas(list.into_iter().map(|s| (s.name, s.meta)).collect(), cx);
                cx.notify();
            });
        }));
    }

    /// The schemas Opens in lists: (name, "9 tables").
    pub(crate) fn offer_schemas(&mut self, schemas: Vec<(String, String)>, cx: &mut Context<Self>) {
        self.schema_list.update(cx, |l, _| l.delegate_mut().set_schemas(schemas));
    }

    pub(crate) fn pick_schema(&mut self, schema: String, cx: &mut Context<Self>) {
        self.picked_schema = Some(schema);
        cx.notify();
    }

    pub(crate) fn open_picked(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut profile = self.profile.clone();
        if let Some(db) = &self.picked_db {
            profile.database = db.clone();
        }
        let schema = self.picked_schema.clone();
        // The schema picked is where it opens (phase 11f), unless it is the
        // server's default anyway.
        if profile.engine != Engine::MySql
            && profile.opens_in.is_none()
            && let Some(schema) = &schema
            && schema != "public"
        {
            profile.opens_in = Some(schema.clone());
        }
        self.finish(profile, schema, true, window, cx);
    }

    /// Saves the profile, opens it, and closes the dialog.
    /// Which dialog this is, for the twin line.
    fn twin_kind(&self) -> twin::TwinKind {
        match &self.kind {
            Kind::New => twin::TwinKind::New,
            Kind::Edit { original, .. } => twin::TwinKind::Edit(original.id),
            Kind::Duplicate { source_id, .. } => twin::TwinKind::Duplicate(*source_id),
        }
    }

    /// Phase 15d: the saved connection the form already describes, on the
    /// form only. Pure (no I/O), so it follows every field change.
    pub(crate) fn twin(&self, cx: &App) -> Option<twin::TwinLine> {
        if self.step != Step::Form {
            return None;
        }
        let form = self.preview_profile(cx);
        twin::twin_line(self.twin_kind(), &form, ProfileStore::global(cx).read(cx).profiles())
    }

    /// Saving a connection the line named is the user's explicit choice to
    /// keep both (decision 16): the pair is recorded so the next launch's
    /// automatic merge doesn't undo it. A Duplicate changed to another
    /// target matches nothing and records nothing.
    fn record_twin(&self, profile: &ConnectionProfile, cx: &mut App) {
        let saved = ProfileStore::global(cx).read(cx).profiles().to_vec();
        if twin::twin_line(self.twin_kind(), profile, &saved).is_some() {
            // QA D4: against every saved copy it matches, not just the one
            // the line named, or the pass would merge it with another.
            let id = profile.id;
            let twins = twin::all_twins(self.twin_kind(), profile, &saved);
            ProfileStore::global(cx).update(cx, |s, cx| {
                for other in twins {
                    s.mark_kept_both(id, other, cx);
                }
            });
        }
    }

    /// "Open {name}" / "Open it": opens the saved connection as Connect does
    /// (asking for its password first when none is kept) and closes the
    /// dialog without saving.
    pub(crate) fn open_twin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(line) = self.twin(cx) else { return };
        self.cancel_connect(cx);
        self.drop_held();
        window.close_dialog(cx);
        let id = line.other;
        if crate::password_prompt::needs_password(id, cx) {
            crate::password_prompt::enter_password(id, window, cx);
        } else {
            ConnectionRegistry::global(cx).update(cx, |c, cx| {
                c.connect_pressed(id, cx);
                c.set_active(id, cx);
            });
        }
    }

    /// "Save anyway": New saves the second copy without connecting; Edit
    /// saves as usual. Either way the pair is recorded as kept both.
    pub(crate) fn save_anyway(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.kind {
            Kind::Edit { .. } => self.save_edit(window, cx),
            _ => self.save_without_connecting(window, cx),
        }
    }

    fn finish(&mut self, mut profile: ConnectionProfile, schema: Option<String>, connect: bool, window: &mut Window, cx: &mut Context<Self>) {
        // The session Connect opened served the checklist; the saved
        // connection opens its own, under its final name.
        self.drop_held();
        keep_stored_tick(&mut profile, cx);
        self.record_twin(&profile, cx);
        let id = profile.id;
        ProfileStore::global(cx).update(cx, |s, cx| {
            s.save(profile.clone(), cx);
            s.note_recent_host(&profile);
        });
        ConnectionRegistry::global(cx).update(cx, |c, cx| {
            if connect {
                c.connect_pressed(id, cx);
                c.set_active(id, cx);
            } else {
                c.activate_idle(id, cx);
            }
            if let Some(schema) = schema {
                c.switch_schema_when_connected(id, schema.into(), cx);
            }
        });
        window.close_dialog(cx);
    }

    /// Unreachable: keep the details and connect later from its tab.
    pub(crate) fn save_without_connecting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.settle_typed(window, cx) {
            return;
        }
        let mut profile = match self.collect(cx) {
            Ok(p) => p,
            Err(e) => {
                self.field_error = Some(e);
                cx.notify();
                return;
            }
        };
        if profile.name.trim().is_empty() {
            profile.name = logic::suggested_name(&profile);
        }
        if profile.environment.is_none() {
            profile.environment = logic::guess_environment(&profile.host);
            if profile.environment == Some(Environment::Production) && !self.reconnect_chosen {
                profile.reconnect = jnana_db::ReconnectMode::Manual;
            }
        }
        self.finish(profile, None, false, window, cx);
    }

    /// Edit: save, and reconnect when the connection is open.
    pub(crate) fn save_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settle_typed(window, cx);
        let mut profile = match self.collect(cx) {
            Ok(p) => p,
            Err(e) => {
                self.pending_focus = Some(e.0);
                self.field_error = Some(e);
                cx.notify();
                return;
            }
        };
        // A password typed for a connection that had none is kept in the
        // keychain, and its sign-in is tried again so its status follows
        // (phase 11f, QA #1 and #2).
        let new_password = match &self.kind {
            Kind::Edit { original, .. } => !profile.password.is_empty() && profile.password != original.password,
            _ => false,
        };
        if new_password {
            if let Kind::Edit { original, .. } = &self.kind
                && original.password.is_empty()
                && original.password_source == PasswordSource::AskEachTime
                && profile.password_source == PasswordSource::AskEachTime
            {
                profile.password_source = PasswordSource::Keychain;
            }
            let id = profile.id;
            cx.defer(move |cx| {
                if let Some(d) = crate::Discovery::try_global(cx)
                    && !matches!(d.read(cx).sign_in(id), jnana_db::found::SignIn::Untried)
                {
                    d.update(cx, |d, cx| d.try_again(id, cx));
                }
            });
        }
        // "Keep in Keychain" unticked with nothing typed: the password isn't
        // carried on in memory either, so Jnana asks for it, as its row says.
        // A connection that is open keeps it until Jnana quits, so it can
        // reconnect.
        if let Kind::Edit { original, open: false } = &self.kind
            && original.password_source == PasswordSource::Keychain
            && profile.password_source == PasswordSource::AskEachTime
            && self.inputs.password.read(cx).value().is_empty()
        {
            profile.password.clear();
        }
        keep_stored_tick(&mut profile, cx);
        // A new query connection limit alone applies at once (the registry
        // follows the saved profile); anything else reconnects.
        let open = match &self.kind {
            Kind::Edit { open: true, original } => logic::needs_reconnect(original, &profile),
            _ => false,
        };
        let id = profile.id;
        self.record_twin(&profile, cx);
        ProfileStore::global(cx).update(cx, |s, cx| {
            s.save(profile.clone(), cx);
            s.note_recent_host(&profile);
        });
        ConnectionRegistry::global(cx).update(cx, |c, cx| {
            // With a change open nothing is closed by a save: the window
            // offers "Reconnect to apply", which asks.
            if open && !c.any_txn(id) {
                c.disconnect(id, cx);
                c.connect(id, crate::Asked::ByPerson, cx);
            }
        });
        window.close_dialog(cx);
    }

    pub(crate) fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Kind::Edit { original, .. } = &self.kind else { return };
        let (id, name) = (original.id, original.display_name());
        Self::ask_delete(id, name, true, window, cx);
    }

    /// The Delete connection alert; `in_dialog`: the Edit dialog under it
    /// closes too.
    fn ask_delete(id: Uuid, name: String, in_dialog: bool, window: &mut Window, cx: &mut App) {
        let title: SharedString = format!("Delete connection {name}?").into();
        let keep_label: SharedString = format!("Keep its scratch file, {name} scratch").into();
        // Kept unless the user unticks it.
        let keep = std::rc::Rc::new(std::cell::Cell::new(true));
        window.open_alert_dialog(cx, move |dialog, _, cx| {
            let muted = cx.theme().muted_foreground;
            let (toggle, read) = (keep.clone(), keep.clone());
            // Deleting closes it, and the server undoes what isn't committed.
            let words = if ConnectionRegistry::global(cx).read(cx).any_txn(id) {
                "It has changes that aren’t committed: deleting it undoes them. Jnana also forgets its settings and saved password."
            } else {
                "Jnana forgets its settings and saved password. The database itself isn’t touched."
            };
            let body = gpui_kit::component::v_flex()
                .gap_3()
                .child(DialogWords::new("delete-connection-text", words))
                .child(
                    gpui_kit::component::v_flex()
                        .gap_1()
                        .child(
                            gpui_kit::component::checkbox::Checkbox::new("delete-keep-scratch")
                                .label(keep_label.clone())
                                .checked(keep.get())
                                .on_change(move |v: &bool, window, _| {
                                    toggle.set(*v);
                                    window.refresh();
                                }),
                        )
                        // Under the label, past the box.
                        .child(gpui_kit::div().pl(gpui_kit::rems(1.375)).text_xs().text_color(muted).child(DialogWords::new("delete-scratch-note", "You’ll still find it with / in the palette."))),
                );
            dialog
                .title(DialogWords::new("delete-connection-title", title.clone()))
                .description(body)
                .question(YesOrNo::new("Delete connection").dangerous().on_yes(move |_, window, cx| {
                    let keep_scratch = read.get();
                    ProfileStore::global(cx).update(cx, |s, cx| s.delete_by_user(id, keep_scratch, cx));
                    // The alert closes itself; the Edit dialog under it goes too.
                    if in_dialog {
                        window.defer(cx, |window, cx| window.close_dialog(cx));
                    }
                }))
        });
    }

    pub(crate) fn duplicate_from_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Kind::Edit { original, .. } = &self.kind else { return };
        let source = self.collect(cx).unwrap_or_else(|_| original.clone());
        let from = original.id;
        self.duplicate_of(source, Some(from), window, cx);
    }

    /// What the form shows of itself: a TNS alias's host and port, and the
    /// Address line while it isn't being typed in and holds no unread string.
    fn sync_shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let put = |state: &Entity<InputState>, value: String, window: &mut Window, cx: &mut Context<Self>| {
            if state.read(cx).value().as_ref() != value {
                state.update(cx, |s, cx| s.set_value(value, window, cx));
            }
        };
        let (host, port) = (self.profile.host.clone(), self.profile.port.to_string());
        put(&self.inputs.alias_host, host, window, cx);
        put(&self.inputs.alias_port, port, window, cx);
        let typing = self.inputs.address.focus_handle(cx).is_focused(window);
        // The focus left the line or Host (Tab, a click on another field):
        // what was typed is taken now, whether or not a Blur comes.
        let host_left = self.host_typed && !self.inputs.host.focus_handle(cx).is_focused(window);
        if (self.address_unread && !typing) || host_left {
            self.settle_typed(window, cx);
            // The header and footer were drawn from the fields as they were.
            cx.defer_in(window, |_, _, cx| cx.notify());
        }
        // A field that can't be read keeps the line as it was.
        if !matches!(self.kind, Kind::Edit { .. }) && !typing && !self.address_unread && self.address_error.is_none() && self.collect(cx).is_ok() {
            let line = self.address_preview(cx);
            if self.inputs.address.read(cx).value().as_ref() != line {
                self.write_address(line, window, cx);
            }
        }
    }

    /// Applies the focus a step change asked for (needs the window).
    pub(crate) fn apply_pending(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.pending_finish) {
            let profile = self.profile.clone();
            self.finish(profile, None, true, window, cx);
            return;
        }
        let placeholder = self.name_placeholder(cx);
        if self.step == Step::Form && matches!(self.kind, Kind::New) && self.name_placeholder_shown != placeholder {
            self.name_placeholder_shown = placeholder.clone();
            self.inputs.name.update(cx, |s, cx| s.set_placeholder(placeholder, window, cx));
        }
        self.sync_shown(window, cx);
        let Some(focus) = self.pending_focus.take() else { return };
        let handle = match focus {
            Focus::Port => self.inputs.port.focus_handle(cx),
            Focus::Host => {
                let tns = matches!(self.profile.engine_settings.oracle.connect_by, OracleConnectBy::Tns(_))
                    && self.profile.engine == Engine::Oracle;
                if tns { self.inputs.user.focus_handle(cx) } else { self.inputs.host.focus_handle(cx) }
            }
            Focus::Database => self.inputs.database.focus_handle(cx),
            Focus::Password => self.inputs.password.focus_handle(cx),
            Focus::SshHost => self.inputs.ssh_host.focus_handle(cx),
            Focus::RowLimit => self.inputs.row_limit.focus_handle(cx),
            Focus::Timeout => self.inputs.timeout.focus_handle(cx),
            Focus::PickFilter => self.inputs.pick_filter.focus_handle(cx),
            Focus::Cancel => self.cancel_focus.clone(),
            Focus::Find => self.find.read(cx).focus.clone(),
            Focus::FindButton => self.find_focus.clone(),
        };
        handle.focus(window, cx);
    }
}

/// Board AC: Confirm commits is the Autocommit tick in the terminal and
/// editor, not a dialog setting, so a save keeps the stored tick as it is
/// (ticked or unticked meanwhile). A new connection keeps what it has.
fn keep_stored_tick(profile: &mut ConnectionProfile, cx: &App) {
    if let Some(stored) = ProfileStore::global(cx).read(cx).profile(profile.id) {
        profile.confirm_commits = stored.confirm_commits;
    }
}

fn close(conn: Arc<Connection>, cx: &mut App) {
    let _ = cx;
    jnana_db::spawn(async move { conn.close().await });
}

impl gpui_kit::Focusable for ConnectionDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}
