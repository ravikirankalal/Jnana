//! The start view (boards `ConnStartScanning`, `ConnStartLater`,
//! `ConnStartNothing`): what the window shows when no connection tab is
//! open, on the first run and later alike. Saved connections, then the ones
//! found on this computer (already imported, each with its sign-in state),
//! the places column with the scan's progress, and — when nothing was found
//! — the New connection panel.
//!
//! The view never opens a connection tab itself: it emits
//! [`jnana_ui::intent::Intent::OpenConnection`] and the shell goes there.

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, Theme,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Input, InputEvent, InputState},
    v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, ElementId, Entity, EventEmitter, FocusHandle, Focusable,
    FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, actions, div, prelude::FluentBuilder as _, rems,
};
use jnana_db::found::SignIn;
use jnana_db::found::reach::Reach;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use crate::profiles::group_label;
use jnana_db::{ConnectionProfile, Engine, Environment};
use jnana_ui::actions::NewConnection;
use jnana_ui::Shortcut;
use jnana_ui::intent::Intent;
use uuid::Uuid;

use crate::dialog::{Entry, Mode, open_connection_dialog, open_with};
use crate::discovery::{Discovery, Progress};
use crate::places;
use crate::profiles::ProfileStore;

actions!(connect_start, [
    /// Select the row above in the start view's list.
    SelectPrevRow,
    /// Select the row below in the start view's list.
    SelectNextRow
]);

const CONTEXT: &str = "ConnectStart";

/// ↑ and ↓ move the list's selection while the find field has focus (a
/// one-line input passes them on).
pub(crate) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        jnana_ui::actions::key_binding("up", Box::new(SelectPrevRow), Some(CONTEXT), cx),
        jnana_ui::actions::key_binding("down", Box::new(SelectNextRow), Some(CONTEXT), cx),
    ]);
}

/// How a row's sign-in reads at its right, and what its button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fix {
    /// Connect opens it.
    Connect,
    /// No working password: Enter password… opens Edit at Password.
    Password,
    /// Needs something Jnana can't do (cloud sign-in, a keyring): Edit….
    Edit,
    /// The sign-in try is running: no button yet.
    Wait,
}

struct Row {
    profile: ConnectionProfile,
    fresh: bool,
    sign_in: SignIn,
    /// Its sign-in was tried in this run (else it is the last one kept).
    this_run: bool,
    /// Whether its server answered the launch's knock (phase 11f).
    reach: Reach,
    /// Phase 15e: the user's own connection, found again by this scan
    /// ("Already saved · also in SQL Developer").
    saved_again: bool,
}

impl Row {
    /// "Already saved · also in SQL Developer": where the scan found it.
    fn saved_again_note(&self) -> Option<String> {
        if !self.saved_again {
            return None;
        }
        let places: Vec<String> = self.profile.also_in.iter().flat_map(|a| a.sources.iter().map(|s| s.label.clone())).collect();
        Some(match places.as_slice() {
            [] => "Already saved".into(),
            [one] => format!("Already saved · also in {one}"),
            [one, rest @ ..] => format!("Already saved · also in {one} and {} more", rest.len()),
        })
    }

    fn fix(&self) -> Fix {
        if self.reach.is_not_answering() {
            return Fix::Wait;
        }
        match &self.sign_in {
            SignIn::Trying => Fix::Wait,
            SignIn::NoPassword | SignIn::Refused { .. } => Fix::Password,
            SignIn::NeedsYou { .. } => Fix::Edit,
            SignIn::Ok { .. } | SignIn::Untried | SignIn::Unreachable { .. } => Fix::Connect,
        }
    }

    /// Names, groups, hosts and databases.
    fn matches(&self, needle: &str) -> bool {
        if needle.is_empty() {
            return true;
        }
        let p = &self.profile;
        let hay = format!("{} {} {} {} {}", p.display_name(), p.group.as_deref().map(group_label).unwrap_or_default(), p.host, p.database, p.user)
            .to_lowercase();
        needle.split_whitespace().all(|w| hay.contains(w))
    }

    /// "MariaDB 11.4" once a sign-in said so.
    fn server(&self) -> Option<&str> {
        match &self.sign_in {
            SignIn::Ok { server, .. } if !server.is_empty() => Some(server),
            SignIn::Refused { server: Some(server), .. } => Some(server),
            _ => None,
        }
    }
}

/// One group of the list: `None` holds the connections without a group.
struct GroupSection {
    group: Option<String>,
    rows: Vec<Row>,
    /// All its connections (the filter may show fewer).
    total: usize,
    folded: bool,
}

/// The start view. One per window, kept by the shell.
pub struct StartView {
    find: Entity<InputState>,
    paste: Entity<InputState>,
    paste_error: Option<String>,
    selected: Option<Uuid>,
    /// Phase 15e: × on the twin notice, until the next launch.
    notice_hidden: bool,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Intent> for StartView {}

impl StartView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let find = cx.new(|cx| InputState::new(window, cx).placeholder("Find a connection, or paste a connection string"));
        let paste = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Or paste a connection string: postgres://user@host:5432/db, a JDBC URL, a psql command")
        });
        let mut subscriptions = vec![
            cx.subscribe_in(&find, window, |this, input, event: &InputEvent, window, cx| this.on_input(input, event, window, cx)),
            cx.subscribe_in(&paste, window, |this, input, event: &InputEvent, window, cx| this.on_input(input, event, window, cx)),
            cx.observe(&ProfileStore::global(cx), |_, _, cx| cx.notify()),
        ];
        if let Some(discovery) = Discovery::try_global(cx) {
            subscriptions.push(cx.observe(&discovery, |_, _, cx| cx.notify()));
        }
        Self { find, paste, paste_error: None, selected: None, notice_hidden: false, _subscriptions: subscriptions }
    }

    /// A readable connection string typed or pasted into either field
    /// opens the New connection form with it; Enter on anything else
    /// connects the selected row.
    fn on_input(&mut self, input: &Entity<InputState>, event: &InputEvent, window: &mut Window, cx: &mut Context<Self>) {
        let text = input.read(cx).value().to_string();
        match event {
            InputEvent::Change => {
                self.paste_error = None;
                // A paste: a whole string arrives at once.
                if text.contains("://") || text.trim_start().starts_with("jdbc:") || text.contains(" -h ") {
                    if let Ok(parsed) = crate::core_api::connection_string(&text) {
                        input.update(cx, |s, cx| s.set_value("", window, cx));
                        // Phase 15d: a string for a saved connection selects
                        // its row instead of starting a draft.
                        match saved_for(&parsed, cx) {
                            Some(id) => self.select(id, cx),
                            None => {
                                open_with(Mode::New, Entry::Pasted(parsed), false, window, cx);
                            }
                        }
                    }
                }
                cx.notify();
            }
            InputEvent::PressEnter { .. } => {
                if let Ok(parsed) = crate::core_api::connection_string(&text) {
                    input.update(cx, |s, cx| s.set_value("", window, cx));
                    open_with(Mode::New, Entry::Pasted(parsed), true, window, cx);
                } else if let Some(id) = self.selected_in(&self.rows(cx), cx) {
                    self.connect(id, window, cx);
                } else if !text.trim().is_empty() && input == &self.paste {
                    self.paste_error = crate::core_api::connection_string(&text).err();
                    cx.notify();
                }
            }
            _ => {}
        }
    }

    /// The list by group (phase 11f): the groups in the order they were
    /// made, then the connections without one; last used first in each.
    /// Folded groups show no rows unless the filter is on.
    fn sections(&self, cx: &App) -> Vec<GroupSection> {
        let discovery = Discovery::try_global(cx);
        let discovery = discovery.as_ref().map(|d| d.read(cx));
        let needle = self.find.read(cx).value().trim().to_lowercase();
        let store = ProfileStore::global(cx);
        let store = store.read(cx);
        let row = |p: &ConnectionProfile| Row {
            profile: p.clone(),
            fresh: discovery.is_some_and(|d| d.is_fresh(p.id)),
            sign_in: discovery.map(|d| d.sign_in(p.id)).unwrap_or(SignIn::Untried),
            this_run: discovery.is_some_and(|d| d.tried_this_run(p.id)),
            reach: discovery.map(|d| d.reach(p.id)).unwrap_or(Reach::Answering),
            saved_again: discovery.is_some_and(|d| d.is_saved_again(p.id)),
        };
        let mut groups: Vec<Option<String>> = store.groups().into_iter().map(|(g, _)| Some(g)).collect();
        groups.push(None);
        let mut out = Vec::new();
        for group in groups {
            let all: Vec<&ConnectionProfile> = store.in_group(group.as_deref()).collect();
            let mut rows: Vec<Row> = all.iter().map(|p| row(p)).filter(|r| r.matches(&needle)).collect();
            rows.sort_by_key(|r| std::cmp::Reverse(r.profile.last_used));
            // An empty group shows only while nothing is typed.
            if rows.is_empty() && (!needle.is_empty() || group.is_none()) {
                continue;
            }
            let folded = needle.is_empty() && group.as_deref().is_some_and(|g| store.is_folded(g));
            out.push(GroupSection { total: all.len(), folded, group, rows });
        }
        out
    }

    /// The rows the keyboard moves through, in list order.
    fn rows(&self, cx: &App) -> Vec<Row> {
        self.sections(cx).into_iter().filter(|s| !s.folded).flat_map(|s| s.rows).collect()
    }

    fn selected_in(&self, rows: &[Row], _: &App) -> Option<Uuid> {
        self.selected.filter(|id| rows.iter().any(|r| r.profile.id == *id)).or_else(|| rows.first().map(|r| r.profile.id))
    }

    fn move_selection(&mut self, by: isize, cx: &mut Context<Self>) {
        let rows = self.rows(cx);
        if rows.is_empty() {
            return;
        }
        let current = self.selected_in(&rows, cx).and_then(|id| rows.iter().position(|r| r.profile.id == id)).unwrap_or(0);
        let next = (current as isize + by).clamp(0, rows.len() as isize - 1) as usize;
        self.selected = Some(rows[next].profile.id);
        cx.notify();
    }

    fn select_prev(&mut self, _: &SelectPrevRow, _: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(-1, cx);
    }

    fn select_next(&mut self, _: &SelectNextRow, _: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(1, cx);
    }

    /// Connect: opens the connection's tab, or, after a refused password,
    /// Edit connection at Password. With no password kept the shell asks
    /// for one first.
    pub fn connect(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        // Needs a password, or it was refused: ask for it, then connect.
        let refused = Discovery::try_global(cx).is_some_and(|d| matches!(d.read(cx).sign_in(id), SignIn::Refused { .. }));
        if refused || crate::password_prompt::needs_password(id, cx) {
            crate::password_prompt::enter_password(id, window, cx);
        } else {
            cx.emit(Intent::OpenConnection(id));
        }
    }

    fn select(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.selected = Some(id);
        cx.notify();
    }
}

impl Focusable for StartView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.find.read(cx).focus_handle(cx)
    }
}

/// "PostgreSQL 15.6" style server text, else `host:port`.
/// The saved connection a pasted string describes (same database and user,
/// `found::same_target`), the first in saved order.
fn saved_for(parsed: &crate::core_api::ParsedConnection, cx: &App) -> Option<Uuid> {
    let mut form = ConnectionProfile::new(parsed.engine);
    parsed.apply_to(&mut form);
    ProfileStore::global(cx).read(cx).saved_match(&form, None).map(|p| p.id)
}

fn server_text(row: &Row) -> String {
    match row.server() {
        Some(server) => server.to_string(),
        None => format!("{}:{}", row.profile.host, row.profile.port),
    }
}

/// The notice's words after "Same database saved twice:".
fn twin_notice_text(a: &ConnectionProfile, b: &ConnectionProfile, more: usize) -> String {
    let mut text = format!("{} and {} sign in to {} as {}.", a.display_name(), b.display_name(), a.database, a.user);
    if more > 0 {
        text.pop();
        text.push_str(&format!(", and {more} more."));
    }
    text
}

/// `host:port/db`, the port left out when it is the engine's own.
fn address(p: &ConnectionProfile) -> String {
    let host = if p.port == p.engine.default_port() || p.port == 0 { p.host.clone() } else { format!("{}:{}", p.host, p.port) };
    if p.database.is_empty() { host } else { format!("{host}/{}", p.database) }
}

/// A row's second line: where it connects and when it was last used.
/// Where it came from is never shown here (phase 11f).
fn second_line(row: &Row) -> String {
    let mut line = address(&row.profile);
    if row.profile.ssh.is_some() {
        line.push_str(" over SSH");
    }
    if let Some(at) = row.profile.last_used {
        line.push_str(&format!(", last used {}", places::ago(at)));
    }
    line
}

/// The status at a row's right: mark, words and their color. Quiet when
/// the server answers and the sign-in works.
fn status(row: &Row, theme: &Theme) -> (&'static str, String, Hsla) {
    match &row.reach {
        Reach::Checking => return ("○", "Checking…".into(), theme.muted_foreground),
        Reach::NotAnswering { .. } => return ("", "Not answering".into(), theme.warning),
        Reach::Answering => {}
    }
    match &row.sign_in {
        SignIn::Ok { .. } if !row.this_run => ("✓", "Signed in last time".into(), theme.success),
        SignIn::Ok { user, .. } if row.fresh => ("✓", format!("Signs in as {user}"), theme.success),
        SignIn::Ok { .. } | SignIn::Untried | SignIn::Unreachable { .. } => ("", String::new(), theme.muted_foreground),
        SignIn::Trying => ("○", "Trying sign-in…".into(), theme.muted_foreground),
        SignIn::NoPassword => ("!", "Needs a password".into(), theme.warning),
        SignIn::Refused { .. } => ("✕", "Password refused".into(), theme.danger),
        SignIn::NeedsYou { what } if what.is_empty() => ("!", "Needs you".into(), theme.warning),
        SignIn::NeedsYou { what } => ("!", what.clone(), theme.warning),
    }
}

/// "PostgreSQL", "MySQL", "MariaDB" (once the server said so), "Oracle".
fn engine_name(row: &Row) -> &'static str {
    match row.profile.engine {
        Engine::Postgres => "PostgreSQL",
        Engine::MySql if engine_mark(row) == jnana_db::EngineMark::MariaDb => "MariaDB",
        Engine::MySql => "MySQL",
        Engine::Oracle => "Oracle",
    }
}

/// The database's mark; the sea lion once the server said it is MariaDB.
fn engine_mark(row: &Row) -> jnana_db::EngineMark {
    match row.profile.mark() {
        jnana_db::EngineMark::MySql if row.server().is_some_and(|s| s.contains("MariaDB")) => jnana_db::EngineMark::MariaDb,
        mark => mark,
    }
}

/// "Nothing listens on localhost at 5432, 3306 or 1521": the summary
/// above the list when servers don't answer (board ConnStartDown).
fn not_answering_summary(rows: &[&Row]) -> Option<String> {
    let down: Vec<&&Row> = rows.iter().filter(|r| r.reach.is_not_answering()).collect();
    if down.is_empty() {
        return None;
    }
    let n = down.len();
    let mut text = if n == 1 {
        "1 of your connections isn’t answering.".to_string()
    } else {
        format!("{n} of your connections aren’t answering.")
    };
    // In list order, each port once.
    let mut local: Vec<u16> = Vec::new();
    for (_, port) in down.iter().filter_map(|r| r.profile.reach_target()).filter(|(host, _)| crate::discovery::is_local(host)) {
        if !local.contains(&port) {
            local.push(port);
        }
    }
    if !local.is_empty() {
        let ports: Vec<String> = local.iter().map(|p| p.to_string()).collect();
        let list = match ports.len() {
            1 => ports[0].clone(),
            n => format!("{} or {}", ports[..n - 1].join(", "), ports[n - 1]),
        };
        let all_local = down.iter().all(|r| r.profile.reach_target().is_some_and(|(h, _)| crate::discovery::is_local(&h)));
        let tail = if local.len() == 1 { "so that server is probably stopped" } else { "so those servers are probably stopped" };
        if all_local {
            text.push_str(&format!(" Nothing listens on localhost at {list}, {tail}."));
        } else {
            text.push_str(&format!(" Nothing listens on localhost at {list}."));
        }
    }
    Some(text)
}

fn env_color(env: Environment, theme: &Theme) -> Hsla {
    match env {
        Environment::Production => theme.danger,
        Environment::Staging => theme.warning,
        // QA D6 (canvas board 2a): Development and Local in muted text.
        _ => theme.muted_foreground,
    }
}

/// QA D6 (canvas board 2a): "⧉ Same as Ledger dev" on a row whose
/// connection has a twin (same database and user, not kept both).
fn twin_note(id: Uuid, cx: &App) -> Option<String> {
    let store = ProfileStore::try_global(cx)?;
    let store = store.read(cx);
    let twin = store.twins_of(id).into_iter().next()?;
    Some(format!("⧉ Same as {}", store.profile(twin)?.display_name()))
}

fn row_id(prefix: &str, id: Uuid) -> ElementId {
    ElementId::Name(format!("{prefix}-{id}").into())
}

/// The database's mark (phase 11f): muted, the text colour when the row
/// is open.
fn glyph(mark: jnana_db::EngineMark, _open: bool, theme: &Theme) -> impl IntoElement + use<> {
    div()
        .size(rems(1.75))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(
            // In its brand colour whether open or not (engine-icons canvas A).
            jnana_ui::engine_mark(mark).size(rems(1.125)).text_color(jnana_ui::engine_color(mark, theme.is_dark())),
        )
}

/// One label/value pair of the open row's details.
fn detail(label: &'static str, value: impl Into<SharedString>, theme: &Theme) -> gpui_kit::Div {
    v_flex()
        .flex_1()
        .min_w_0()
        .gap_0p5()
        .child(div().text_xs().text_color(theme.muted_foreground).child(label))
        .child(div().text_sm().truncate().child(value.into()))
}

/// What the Start view and the New connection dialog say while looking is
/// switched off for this run (`JNANA_NO_DISCOVERY`).
pub(crate) const LOOKING_OFF: &str = "Looking for databases on this computer is off for this run.";
/// The way on when nothing was looked for or found.
pub(crate) const MAKE_ONE: &str = "Make one yourself: it takes a host, a user and a password.";

/// The header's line under its title. With looking switched off for this
/// run (last QA), it says so rather than "found no databases".
fn header_subtitle(nothing: bool, off: bool) -> &'static str {
    match (nothing, off) {
        (true, true) => "Looking for databases on this computer is off for this run. Make one yourself: it takes a host, a user and a password.",
        (true, false) => "Jnana found no databases on this computer. Make one yourself: it takes a host, a user and a password.",
        (false, _) => "Connect opens one; Edit changes it first.",
    }
}

/// The line under the places list.
fn places_note(running: bool, first: bool, nothing: bool, off: bool) -> &'static str {
    if off && !running {
        "Looking is off for this run: nothing was looked for."
    } else if running && first {
        "Started by itself on first run. Only read, on this computer; nothing leaves it."
    } else if running {
        "Only read, on this computer; nothing leaves it."
    } else if nothing {
        "Nothing found."
    } else {
        "Rescans only when you ask. New ones show up tinted “just found”."
    }
}

impl StartView {
    fn render_header(&self, nothing: bool, progress: &Progress, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let subtitle = header_subtitle(nothing, crate::discovery::scanning_off());
        let scan = Discovery::try_global(cx);
        h_flex()
            .items_start()
            .gap_4()
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .child(div().text_xl().font_weight(FontWeight::SEMIBOLD).child("Connect to a database"))
                    .child(div().text_sm().text_color(theme.muted_foreground).child(subtitle)),
            )
            .child(
                h_flex()
                    .flex_none()
                    .gap_2()
                    .when_some(scan.filter(|_| !progress.running), |row, scan| {
                        let off = crate::discovery::scanning_off();
                        row.child(
                            Button::new("start-scan-again")
                                .outline()
                                .label("Scan again")
                                .disabled(off)
                                .when(off, |b| b.tooltip("Looking for databases is off for this run (JNANA_NO_DISCOVERY)."))
                                .on_click(move |_, _, cx| scan.update(cx, |d, cx| d.scan_again(cx))),
                        )
                    })
                    .when(!nothing, |row| {
                        row.child(
                            Button::new("start-new-connection")
                                .primary()
                                .label("New connection…")
                                .on_click(|_, window, cx| open_connection_dialog(Mode::New, window, cx)),
                        )
                        .child(
                            h_flex()
                                .gap_1()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(Shortcut::new(Box::new(NewConnection), None).plain())
                                .child("again"),
                        )
                    }),
            )
    }

    fn render_counts(&self, rows: &[&Row], progress: &Progress, theme: &Theme) -> AnyElement {
        let n = rows.len();
        // Phase 15e: after a scan, "3 found · 1 already saved".
        if !progress.running && progress.finished_at.is_some() && progress.already_saved > 0 {
            return h_flex()
                .id("start-counts")
                .flex_none()
                .gap_1()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(format!("{} found ·", progress.found))
                .child(div().font_weight(FontWeight::MEDIUM).text_color(theme.foreground).child(format!("{} already saved", progress.already_saved)))
                .into_any_element();
        }
        let text = if progress.running {
            format!("{} found so far", progress.found)
        } else if n == 1 {
            "1 connection".to_string()
        } else {
            format!("{n} connections")
        };
        div().id("start-counts").flex_none().text_xs().text_color(theme.muted_foreground).child(text).into_any_element()
    }

    /// Phase 15e: "⧉ Same database saved twice: {A} and {B} sign in to {db}
    /// as {user}." for a pair whose safety differs and isn't kept both, with
    /// Compare… (the sheet) and × (hidden until the next launch). One line:
    /// with several pairs, the first, then "and N more".
    fn render_twin_notice(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.notice_hidden {
            return None;
        }
        let theme = cx.theme().clone();
        let store = ProfileStore::global(cx);
        let store = store.read(cx);
        let pairs = store.asking_pairs();
        let (a, b) = *pairs.first()?;
        let (pa, pb) = (store.profile(a)?, store.profile(b)?);
        let text = twin_notice_text(pa, pb, pairs.len() - 1);
        Some(
            h_flex()
                .id("start-twin-notice")
                .test_support()
                .gap_2p5()
                .text_sm()
                .child(div().flex_none().text_color(theme.primary).child("⧉"))
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .text_color(theme.muted_foreground)
                        .child(div().flex_none().font_weight(FontWeight::MEDIUM).text_color(theme.foreground).child("Same database saved twice:"))
                        .child(div().truncate().child(text)),
                )
                .child(
                    Button::new("start-twin-compare")
                        .outline()
                        .xsmall()
                        .label("Compare…")
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(Intent::CompareConnections { a, b }))),
                )
                .child(
                    Button::new("start-twin-dismiss")
                        .ghost()
                        .xsmall()
                        .icon(IconName::Close)
                        .accessibility_label("Dismiss")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.notice_hidden = true;
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }

    /// The summary of servers that don't answer, with Check again.
    fn render_reach_summary(&self, rows: &[&Row], cx: &mut Context<Self>) -> Option<AnyElement> {
        let text = not_answering_summary(rows)?;
        let theme = cx.theme().clone();
        let checking = Discovery::try_global(cx).is_some_and(|d| d.read(cx).is_checking());
        Some(
            h_flex()
                .id("start-not-answering")
                .test_support()
                .gap_3()
                .px_3()
                .py_2()
                .rounded(theme.radius)
                .bg(theme.warning.opacity(0.1))
                .text_sm()
                .child(div().flex_none().size(rems(0.5)).rounded_full().bg(theme.warning))
                .child(div().flex_1().min_w_0().child(text))
                .child(
                    Button::new("start-check-again")
                        .link()
                        .small()
                        .label("Check again")
                        .disabled(checking)
                        .on_click(|_, _, cx| {
                            if let Some(d) = Discovery::try_global(cx) {
                                d.update(cx, |d, cx| d.check_again(cx));
                            }
                        }),
                )
                .into_any_element(),
        )
    }

    fn render_row(&self, row: &Row, open: bool, top: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let id = row.profile.id;
        let p = &row.profile;
        let (mark, words, color) = status(row, &theme);
        let fix = row.fix();
        let action: Option<AnyElement> = match fix {
            Fix::Wait => None,
            Fix::Connect if open => None,
            Fix::Connect => Some(
                Button::new(row_id("start-connect", id))
                    .ghost()
                    .small()
                    .label("Connect")
                    .on_click(cx.listener(move |this, _, window, cx| this.connect(id, window, cx)))
                    .into_any_element(),
            ),
            Fix::Password => Some(
                Button::new(row_id("start-password", id))
                    .outline()
                    .small()
                    .label("Enter password…")
                    .on_click(move |_, window, cx| crate::password_prompt::enter_password(id, window, cx))
                    .into_any_element(),
            ),
            Fix::Edit => Some(
                Button::new(row_id("start-edit", id))
                    .outline()
                    .small()
                    .label("Edit…")
                    .on_click(move |_, window, cx| open_connection_dialog(Mode::Edit(id, None), window, cx))
                    .into_any_element(),
            ),
        };
        let environment = p.environment;
        let twin = twin_note(id, cx);
        let line = h_flex()
            .gap_3()
            .child(glyph(engine_mark(row), open, &theme))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        h_flex()
                            .gap_2()
                            .min_w_0()
                            .child(div().min_w_0().truncate().text_sm().font_weight(FontWeight::MEDIUM).child(p.display_name()))
                            .children(environment.map(|e| div().flex_none().text_sm().text_color(env_color(e, &theme)).child(e.label())))
                            .when(row.fresh, |line| {
                                line.child(
                                    div()
                                        .flex_none()
                                        .px_1p5()
                                        .rounded(theme.radius)
                                        .bg(theme.info.opacity(0.15))
                                        .text_xs()
                                        .text_color(theme.info)
                                        .child("just found"),
                                )
                            })
                            .children(row.saved_again_note().map(|note| {
                                div()
                                    .id(row_id("start-saved-again", id))
                                    .test_support()
                                    .min_w_0()
                                    .truncate()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(note)
                            })),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_xs()
                            .font_family(theme.mono_font_family.clone())
                            .text_color(theme.muted_foreground)
                            .child(second_line(row)),
                    ),
            )
            .children(twin.map(|note| {
                div()
                    .id(row_id("start-twin", id))
                    .test_support()
                    .flex_none()
                    .max_w(rems(12.))
                    .truncate()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(note)
            }))
            .child(
                h_flex()
                    .flex_none()
                    .w(rems(13.))
                    .gap_1p5()
                    .text_sm()
                    .text_color(color)
                    .child(div().w(rems(0.75)).child(mark))
                    .child(div().truncate().child(words)),
            )
            .child(h_flex().flex_none().w(rems(8.)).justify_end().children(action));
        let selected_bg = theme.list_active;
        v_flex()
            .id(row_id("start-row", id))
            .test_support()
            .px_2p5()
            .py_2()
            .gap_3()
            .when(row.fresh && !open, |r| r.bg(theme.info.opacity(0.06)))
            .when(open, |r| r.bg(selected_bg))
            // The first row's fill follows the list's rounded top.
            .when(top, |r| r.rounded_t(theme.radius_lg))
            .when(!open, |r| r.hover(|s| s.bg(theme.list_hover)))
            .on_click(cx.listener(move |this, e: &gpui_kit::ClickEvent, window, cx| {
                if e.click_count() > 1 {
                    this.connect(id, window, cx);
                } else {
                    this.select(id, cx);
                }
            }))
            .child(line)
            .when(open, |r| r.child(self.render_details(row, cx)))
            .into_any_element()
    }

    /// The open row's details and actions. A server that doesn't answer
    /// gets a note and Check again / Connect anyway first.
    fn render_details(&self, row: &Row, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let p = &row.profile;
        let id = p.id;
        let user = match &row.sign_in {
            SignIn::Ok { user, .. } => user.clone(),
            _ if p.user.is_empty() => p.engine.default_user().to_string(),
            _ => p.user.clone(),
        };
        let safety = format!(
            "{} · {}",
            p.environment.map(|e| e.label()).unwrap_or("No environment"),
            if p.read_only { "read only" } else { "defaults" }
        );
        let database = if p.database.is_empty() { "—".to_string() } else { p.database.clone() };
        let group = p.group.as_deref().map(group_label).unwrap_or_else(|| "No group".into());
        let opens_in = p.opens_in().map(|s| s.to_string()).unwrap_or_else(|| "Server default".into());
        let url = p.to_url(false);
        let down = match &row.reach {
            Reach::NotAnswering { at, detail } => Some((*at, detail.clone())),
            _ => None,
        };
        let note = down.as_ref().map(|(at, detail)| {
            let target = p.reach_target().map(|(h, port)| format!("{h}:{port}")).unwrap_or_else(|| address(p));
            let launch = Discovery::try_global(cx).and_then(|d| d.read(cx).checked_at()).is_some_and(|(_, launch)| launch);
            let when = format!("Checked at {}{}", jnana_ui::status::clock(*at), if launch { ", when Jnana started" } else { "" });
            let usual = (p.ssh.is_none() && p.port == p.engine.default_port())
                .then(|| format!(" {} usually listens on {}; start the server, then Check again.", engine_name(row), p.port))
                .unwrap_or_else(|| " Start the server, then Check again.".into());
            let first = if detail == "Connection refused" {
                format!("Nothing answers on {target}.")
            } else {
                format!("{target}: {detail}.")
            };
            v_flex()
                .id("start-row-note")
            .test_support()
                .gap_0p5()
                .child(div().text_sm().text_color(theme.warning).child(first))
                .child(div().text_xs().text_color(theme.muted_foreground).child(format!("{when}.{usual}")))
        });
        let connect_label = match (down.is_some(), row.fix()) {
            (true, _) => "Connect anyway",
            (_, Fix::Password) => "Enter password…",
            _ => "Connect",
        };
        let last = p.last_used.map(|at| format!("Last used {}", places::ago(at)));
        v_flex()
            .pl(rems(2.5))
            .gap_3()
            .child(
                h_flex()
                    .gap_4()
                    .child(detail("Signs in as", user, &theme))
                    .child(detail("Database", database, &theme))
                    .child(detail("Server", server_text(row), &theme)),
            )
            .child(
                h_flex()
                    .gap_4()
                    .child(detail("Group", group, &theme))
                    .child(detail("Opens in", opens_in, &theme))
                    .child(detail("Safety", safety, &theme)),
            )
            .children(note)
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .when(down.is_some(), |r| {
                        r.child(
                            Button::new("start-open-check-again")
                                .primary()
                                .small()
                                .label("Check again")
                                .on_click(|_, _, cx| {
                                    if let Some(d) = Discovery::try_global(cx) {
                                        d.update(cx, |d, cx| d.check_again(cx));
                                    }
                                }),
                        )
                    })
                    .child({
                        let b = Button::new("start-open-connect").small().label(connect_label);
                        let b = if down.is_some() { b.outline() } else { b.primary() };
                        b.on_click(cx.listener(move |this, _, window, cx| this.connect(id, window, cx)))
                    })
                    .child(
                        Button::new("start-open-edit")
                            .ghost()
                            .small()
                            .label("Edit…")
                            .on_click(move |_, window, cx| open_connection_dialog(Mode::Edit(id, None), window, cx)),
                    )
                    .child(
                        Button::new("start-open-move")
                            .ghost()
                            .small()
                            .label("Move to group…")
                            .on_click(move |_, window, cx| crate::groups_ui::open_move_to_group(id, window, cx)),
                    )
                    .child(
                        Button::new("start-open-duplicate")
                            .ghost()
                            .small()
                            .label("Duplicate…")
                            .on_click(move |_, window, cx| open_connection_dialog(Mode::Duplicate(id), window, cx)),
                    )
                    // Not answering: the fixes first, the rest kept short.
                    .when(down.is_none(), |r| {
                        r.child(
                            Button::new("start-open-copy")
                                .ghost()
                                .small()
                                .label("Copy connection string")
                                .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(url.clone()))),
                        )
                    })
                    .child(
                        Button::new("start-open-delete")
                            .ghost()
                            .small()
                            .label("Delete…")
                            .on_click(move |_, window, cx| crate::dialog::confirm_delete_connection(id, window, cx)),
                    )
                    .children(last.map(|l| div().ml_auto().text_xs().text_color(theme.muted_foreground).child(l))),
            )
    }

    /// A group's heading: fold mark, name, count; right-click for Rename,
    /// Ungroup, Delete. Click folds and unfolds.
    fn render_group_header(&self, section: &GroupSection, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let label = section.group.as_deref().map(group_label).unwrap_or_else(|| "No group".into());
        let id_text = section.group.clone().unwrap_or_else(|| "none".into());
        let path = section.group.clone();
        let fold_path = path.clone();
        let folded = section.folded;
        let header = h_flex()
            .id(ElementId::Name(format!("start-group-{id_text}").into()))
            .test_support()
            .gap_1p5()
            .px_2p5()
            .pt_2()
            .pb_1()
            .text_xs()
            .when(path.is_some(), |h| {
                h.cursor_pointer()
                    .hover(|s| s.bg(theme.list_hover))
                    .on_click(move |_, _, cx| {
                        if let Some(g) = &fold_path {
                            ProfileStore::global(cx).update(cx, |s, cx| s.set_folded(g, !folded, cx));
                        }
                    })
            })
            .child(
                div()
                    .w(rems(0.75))
                    .text_color(theme.muted_foreground)
                    .child(if path.is_none() { "" } else if folded { "▸" } else { "▾" }),
            )
            .child(div().font_weight(FontWeight::MEDIUM).child(label))
            .child(div().text_color(theme.muted_foreground).child(section.total.to_string()));
        match path {
            Some(g) => header
                .context_menu(move |menu, _, _| {
                    let (rename, ungroup, delete) = (g.clone(), g.clone(), g.clone());
                    menu.item(PopupMenuItem::new("Rename group…").on_click(move |_, window, cx| {
                        crate::groups_ui::open_rename_group(rename.clone(), window, cx)
                    }))
                    .item(PopupMenuItem::new("Ungroup").on_click(move |_, _, cx| {
                        ProfileStore::global(cx).update(cx, |s, cx| s.ungroup(&ungroup, cx))
                    }))
                    .separator()
                    .item(PopupMenuItem::new("Delete group…").on_click(move |_, window, cx| {
                        crate::groups_ui::confirm_delete_group(delete.clone(), window, cx)
                    }))
                })
                .into_any_element(),
            None => header.into_any_element(),
        }
    }

    fn render_list(&self, sections: &[GroupSection], progress: &Progress, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let flat: Vec<&Row> = sections.iter().filter(|s| !s.folded).flat_map(|s| s.rows.iter()).collect();
        let selected = self.selected.filter(|id| flat.iter().any(|r| r.profile.id == *id)).or_else(|| flat.first().map(|r| r.profile.id));
        // Headings only when there are groups to tell apart.
        let headed = sections.iter().any(|s| s.group.is_some());
        let mut children: Vec<AnyElement> = Vec::new();
        for section in sections {
            if headed {
                children.push(self.render_group_header(section, cx));
            }
            if section.folded {
                continue;
            }
            if section.rows.is_empty() {
                children.push(
                    div()
                        .px_2p5()
                        .py_2()
                        .pl(rems(2.25))
                        .text_xs()
                        .text_color(theme.muted_foreground)
                        .child("Empty. Move to group… on a connection puts it here.")
                        .into_any_element(),
                );
            }
            for row in &section.rows {
                let top = !headed && children.is_empty();
                children.push(self.render_row(row, selected == Some(row.profile.id), top, cx));
            }
        }
        let empty = flat.is_empty() && !sections.iter().any(|s| s.folded);
        let footer = if empty && progress.running {
            "Nothing yet · each is in Jnana as soon as it shows up"
        } else if empty {
            "No connection matches"
        } else if progress.running {
            "Each is in Jnana as soon as it shows up"
        } else {
            "↑↓ moves the selection, which shows its details"
        };
        v_flex()
            .id("start-list")
            .rounded(theme.radius_lg)
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            // A hairline between rows; the first row's top is the box's border.
            .children(children.into_iter().enumerate().map(|(ix, child)| {
                div().when(ix > 0, |d| d.border_t_1().border_color(theme.border)).child(child)
            }))
            .child(
                div()
                    .px_2p5()
                    .py_1p5()
                    .border_t_1()
                    .border_color(theme.border)
                    .bg(theme.muted)
                    .rounded_b(theme.radius_lg)
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(footer),
            )
    }

    /// Nothing found: the New connection panel, then Find DBeaver….
    fn render_nothing(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let tile = |engine: Engine, name: &'static str, detail: &'static str| {
            Button::new(ElementId::Name(format!("start-engine-{}", engine.short()).into()))
                .outline()
                .flex_1()
                .min_w_0()
                .h(rems(3.75))
                .justify_start()
                .accessibility_label(name)
                .child(
                    v_flex()
                        .items_start()
                        .gap_0p5()
                        .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(name))
                        .child(div().text_xs().text_color(theme.muted_foreground).child(detail)),
                )
                .on_click(move |_, window, cx| {
                    open_with(Mode::New, Entry::Engine(engine), false, window, cx);
                })
        };
        v_flex()
            .gap_4()
            .child(
                v_flex()
                    .id("start-nothing")
            .test_support()
                    .gap_4()
                    .p_5()
                    .rounded(theme.radius_lg)
                    .border_1()
                    .border_color(theme.primary)
                    .bg(theme.list_active)
                    .child(
                        h_flex()
                            .gap_3()
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_0p5()
                                    .child(div().font_weight(FontWeight::SEMIBOLD).child("New connection"))
                                    .child(
                                        div()
                                            .text_sm()
                                            .text_color(theme.muted_foreground)
                                            .child("PostgreSQL, MySQL, MariaDB or Oracle. Nothing else to install."),
                                    ),
                            )
                            .child(
                                Button::new("start-new-connection")
                                    .primary()
                                    .label("New connection…")
                                    .on_click(|_, window, cx| open_connection_dialog(Mode::New, window, cx)),
                            )
                            .child(
                                h_flex()
                                    .gap_1()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child(Shortcut::new(Box::new(NewConnection), None).plain())
                                    .child("again"),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .child(tile(Engine::Postgres, "PostgreSQL", "Port 5432"))
                            .child(tile(Engine::MySql, "MySQL or MariaDB", "Port 3306"))
                            .child(tile(Engine::Oracle, "Oracle", "Port 1521, service name or SID")),
                    )
                    .child(Input::new(&self.paste).id("start-paste").aria_label("Paste a connection string"))
                    .children(self.paste_error.clone().map(|e| div().text_xs().text_color(theme.danger).child(e))),
            )
            .children(self.render_dbeaver_card(cx))
    }

    /// "Using DBeaver from another folder?" with Find DBeaver…: only when
    /// the scan could not read DBeaver (the import dialog is the fallback).
    fn render_dbeaver_card(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme().clone();
        if !Discovery::try_global(cx).is_some_and(|d| d.read(cx).dbeaver_unread()) {
            return None;
        }
        Some(
                h_flex()
                    .id("start-dbeaver")
                    .gap_3()
                    .px_4()
                    .py_3()
                    .rounded(theme.radius_lg)
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_0p5()
                            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child("Using DBeaver from another folder?"))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.muted_foreground)
                                    .child("Show Jnana where it is and its connections come in like the rest."),
                            ),
                    )
                    .child(
                        Button::new("start-find-dbeaver")
                            .outline()
                            .label("Find DBeaver…")
                            .on_click(|_, window, cx| crate::doors::open_import_dbeaver(window, cx)),
                    ).into_any_element(),
        )
    }

    fn render_places(&self, progress: &Progress, nothing: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let Some(discovery) = Discovery::try_global(cx) else { return div().into_any_element() };
        let first = !discovery.read(cx).has_scanned();
        let note = places_note(progress.running, first, nothing, crate::discovery::scanning_off());
        v_flex()
            .id("start-places")
            .test_support()
            .flex_none()
            .w(rems(16.5))
            .gap_2()
            .child(places::header(progress, &discovery, &theme, cx))
            .child(places::rows(progress, &theme))
            .child(
                v_flex()
                    .pt_2()
                    .gap_1()
                    .items_start()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(note)
                    .child(
                        Button::new("start-where-jnana-looks")
                            .link()
                            .xsmall()
                            .label("Where Jnana looks…")
                            .on_click(|_, window, cx| places::open_where_jnana_looks(window, cx)),
                    ),
            )
            .into_any_element()
    }
}

impl Render for StartView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let progress = Discovery::try_global(cx).map(|d| d.read(cx).progress().clone()).unwrap_or_default();
        let sections = self.sections(cx);
        let all: Vec<&Row> = sections.iter().flat_map(|s| s.rows.iter()).collect();
        let any = !ProfileStore::global(cx).read(cx).profiles().is_empty();
        let nothing = !any && !progress.running;
        let main: AnyElement = if nothing {
            self.render_nothing(cx).into_any_element()
        } else {
            v_flex()
                .gap_3()
                .children(self.render_reach_summary(&all, cx))
                .child(
                    h_flex()
                        .gap_3()
                        .child(
                            Input::new(&self.find)
                                .id("start-find")
                                .flex_1()
                                .prefix(Icon::new(IconName::Search).small().text_color(theme.muted_foreground))
                                .aria_label("Find a connection, or paste a connection string"),
                        )
                        .child(self.render_counts(&all, &progress, &theme)),
                )
                .children(self.render_twin_notice(cx))
                .child(self.render_list(&sections, &progress, cx))
                .children(self.render_dbeaver_card(cx))
                .into_any_element()
        };
        div()
            .id("start-view")
            .test_support()
            .key_context(CONTEXT)
            .on_action(cx.listener(Self::select_prev))
            .on_action(cx.listener(Self::select_next))
            .size_full()
            .overflow_y_scroll()
            .bg(theme.background)
            .child(
                v_flex()
                    .max_w(rems(71.))
                    .px_11()
                    .pt_10()
                    .pb_8()
                    .gap_5()
                    .child(self.render_header(nothing, &progress, cx))
                    .child(
                        h_flex()
                            .items_start()
                            .gap_6()
                            .child(div().flex_1().min_w_0().child(main))
                            .child(self.render_places(&progress, nothing, cx)),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use super::*;

    /// QA D6: twins say "⧉ Same as …" on both rows; kept both, neither does.
    #[gpui_kit::test]
    fn twin_rows_say_which_connection_they_are_the_same_as(cx: &mut gpui_kit::TestAppContext) {
        let make = |name: &str, env: Environment| {
            let mut p = ConnectionProfile::new(Engine::Postgres);
            p.name = name.into();
            p.host = "db.example.internal".into();
            p.database = "ledger".into();
            p.user = "app".into();
            p.environment = Some(env);
            p
        };
        let (a, b) = (make("Ledger", Environment::Production), make("Ledger dev", Environment::Development));
        let s = cx.update(|cx| crate::profiles::install(cx, None));
        s.update(cx, |s, cx| {
            s.insert_for_test(a.clone(), cx);
            s.insert_for_test(b.clone(), cx);
        });
        cx.update(|cx| {
            assert_eq!(twin_note(a.id, cx).as_deref(), Some("⧉ Same as Ledger dev"));
            assert_eq!(twin_note(b.id, cx).as_deref(), Some("⧉ Same as Ledger"));
        });
        s.update(cx, |s, cx| s.mark_kept_both(a.id, b.id, cx));
        cx.update(|cx| assert!(twin_note(a.id, cx).is_none()));
    }

    fn row(port: u16, engine: Engine, reach: Reach) -> Row {
        let mut profile = ConnectionProfile::new(engine);
        profile.host = "localhost".into();
        profile.port = port;
        Row { profile, fresh: false, sign_in: SignIn::Untried, this_run: false, reach, saved_again: false }
    }

    fn down() -> Reach {
        Reach::NotAnswering { at: SystemTime::now(), detail: "Connection refused".into() }
    }

    /// Phase 15e: the notice's line, with "and N more" for more pairs.
    /// Last QA: with looking off for this run, it doesn't say it found
    /// nothing; it says it didn't look.
    #[test]
    fn looking_off_says_so_instead_of_nothing_found() {
        assert!(header_subtitle(true, true).starts_with("Looking for databases on this computer is off for this run."));
        assert!(header_subtitle(true, false).starts_with("Jnana found no databases"));
        assert_eq!(places_note(false, true, true, true), "Looking is off for this run: nothing was looked for.");
        assert_eq!(places_note(false, false, true, false), "Nothing found.");
    }

    #[test]
    fn the_twin_notice_names_the_first_pair() {
        let mut a = ConnectionProfile::new(Engine::Postgres);
        a.name = "Ledger".into();
        a.database = "ledger".into();
        a.user = "app_ledger".into();
        let mut b = a.clone();
        b.name = "Ledger dev".into();
        assert_eq!(twin_notice_text(&a, &b, 0), "Ledger and Ledger dev sign in to ledger as app_ledger.");
        assert_eq!(twin_notice_text(&a, &b, 2), "Ledger and Ledger dev sign in to ledger as app_ledger, and 2 more.");
    }

    /// Phase 15e: a saved row the scan found again names the place.
    #[test]
    fn a_saved_row_found_again_says_where() {
        let mut r = row(1521, Engine::Oracle, Reach::Answering);
        assert!(r.saved_again_note().is_none());
        r.saved_again = true;
        r.profile.also_in = Some(jnana_db::found::AlsoIn {
            sources: vec![jnana_db::found::SourceRef { place: "sqldeveloper", label: "SQL Developer".into(), detail: None, has_password: false }],
            scripts: 0,
            history: 0,
        });
        assert_eq!(r.saved_again_note().as_deref(), Some("Already saved · also in SQL Developer"));
    }

    #[test]
    fn the_summary_names_the_ports_once() {
        let rows = [row(5432, Engine::Postgres, down()), row(3306, Engine::MySql, down()), row(1521, Engine::Oracle, down()), row(5432, Engine::Postgres, down())];
        let refs: Vec<&Row> = rows.iter().collect();
        assert_eq!(
            not_answering_summary(&refs).as_deref(),
            Some("4 of your connections aren’t answering. Nothing listens on localhost at 5432, 3306 or 1521, so those servers are probably stopped.")
        );
        let fine = [row(5432, Engine::Postgres, Reach::Answering)];
        let refs: Vec<&Row> = fine.iter().collect();
        assert_eq!(not_answering_summary(&refs), None, "answering rows stay quiet");
    }

    #[test]
    fn rows_say_nothing_when_the_server_answers_and_sign_in_works() {
        let theme = Theme::default();
        assert_eq!(status(&row(5432, Engine::Postgres, Reach::Answering), &theme).1, "");
        assert_eq!(status(&row(5432, Engine::Postgres, Reach::Checking), &theme).1, "Checking…");
        assert_eq!(status(&row(5432, Engine::Postgres, down()), &theme).1, "Not answering");
    }
}
