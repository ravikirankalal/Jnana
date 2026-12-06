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
    ActiveTheme as _, Icon, IconName, Sizable as _, Theme, WindowExt as _,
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
use jnana_db::found::{Candidate, SignIn, SourceRef};
use jnana_db::{ConnectionProfile, Engine, Environment};
use jnana_ui::actions::NewConnection;
use jnana_ui::Shortcut;
use jnana_ui::intent::Intent;
use uuid::Uuid;

use crate::dialog::{Entry, Mode, Section, logic, open_connection_dialog, open_with};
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
    found: bool,
    fresh: bool,
    sign_in: SignIn,
}

impl Row {
    fn fix(&self) -> Fix {
        match &self.sign_in {
            SignIn::Trying => Fix::Wait,
            SignIn::NoPassword | SignIn::Refused { .. } => Fix::Password,
            SignIn::NeedsYou { .. } | SignIn::Unreachable { .. } => Fix::Edit,
            SignIn::Ok { .. } | SignIn::Untried => Fix::Connect,
        }
    }

    /// Where it sorts in the found group: signs in, then being tried,
    /// needs you, no password, refused, can't reach.
    fn rank(&self) -> u8 {
        match &self.sign_in {
            SignIn::Ok { .. } => 0,
            SignIn::Trying | SignIn::Untried => 1,
            SignIn::NeedsYou { .. } => 2,
            SignIn::NoPassword => 3,
            SignIn::Refused { .. } => 4,
            SignIn::Unreachable { .. } => 5,
        }
    }

    fn sources(&self) -> &[SourceRef] {
        self.profile.origin.as_ref().map(|o| o.sources.as_slice()).unwrap_or(&[])
    }

    fn matches(&self, needle: &str) -> bool {
        if needle.is_empty() {
            return true;
        }
        let p = &self.profile;
        let hay = format!(
            "{} {} {} {} {}",
            p.display_name(),
            p.host,
            p.database,
            p.user,
            self.sources().iter().map(|s| s.label.as_str()).collect::<Vec<_>>().join(" ")
        )
        .to_lowercase();
        needle.split_whitespace().all(|w| hay.contains(w))
    }
}

/// The start view. One per window, kept by the shell.
pub struct StartView {
    find: Entity<InputState>,
    paste: Entity<InputState>,
    paste_error: Option<String>,
    selected: Option<Uuid>,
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
        Self { find, paste, paste_error: None, selected: None, _subscriptions: subscriptions }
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
                        open_with(Mode::New, Entry::Pasted(parsed), false, window, cx);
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

    /// Every row, in list order: Saved first, then the found ones.
    fn rows(&self, cx: &App) -> Vec<Row> {
        let discovery = Discovery::try_global(cx);
        let discovery = discovery.as_ref().map(|d| d.read(cx));
        let needle = self.find.read(cx).value().trim().to_lowercase();
        let mut saved = Vec::new();
        let mut found = Vec::new();
        for p in ProfileStore::global(cx).read(cx).profiles() {
            let row = Row {
                profile: p.clone(),
                found: p.origin.is_some(),
                fresh: discovery.is_some_and(|d| d.is_fresh(p.id)),
                sign_in: discovery.map(|d| d.sign_in(p.id)).unwrap_or(SignIn::Untried),
            };
            if !row.matches(&needle) {
                continue;
            }
            if row.found { found.push(row) } else { saved.push(row) }
        }
        found.sort_by_key(|r| r.rank());
        saved.extend(found);
        saved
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

    /// Connect: opens the connection's tab, or — without a working
    /// password — Edit connection at Password.
    pub fn connect(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let needs_password = Discovery::try_global(cx)
            .is_some_and(|d| matches!(d.read(cx).sign_in(id), SignIn::NoPassword | SignIn::Refused { .. }));
        if needs_password {
            open_connection_dialog(Mode::Edit(id, Some(Section::Password)), window, cx);
        } else {
            cx.emit(Intent::OpenConnection(id));
        }
    }

    fn select(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.selected = Some(id);
        cx.notify();
    }

    /// Find DBeaver…: the user shows Jnana a DBeaver folder; its
    /// connections come in like the rest.
    fn find_dbeaver(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Some(path) = picked.await.ok().and_then(Result::ok).flatten().and_then(|p| p.into_iter().next()) else {
                return;
            };
            let read = cx
                .background_spawn(async move {
                    jnana_db::import::dbeaver::locate::open(&path).map(|ws| (ws.root.clone(), jnana_db::import::dbeaver::read(&ws)))
                })
                .await;
            _ = this.update_in(cx, |_, window, cx| match read {
                Ok((root, found)) => {
                    let Some(discovery) = Discovery::try_global(cx) else { return };
                    let folder = root.display().to_string();
                    for c in found.connections {
                        let scripts = found.scripts.iter().filter(|s| s.connection.as_deref() == Some(c.dbeaver_id.as_str())).count();
                        let has_password = !c.profile.password.is_empty();
                        let candidate = Candidate {
                            key: jnana_db::found::key(&c.profile),
                            profile: c.profile,
                            sources: vec![SourceRef { place: "dbeaver", label: "DBeaver".into(), detail: Some(folder.clone()), has_password }],
                            needs_you: c.needs_you,
                            scripts,
                            history: 0,
                        };
                        discovery.update(cx, |d, cx| d.add_found(candidate, cx));
                    }
                    cx.notify();
                }
                Err(e) => {
                    window.push_notification(gpui_kit::component::notification::Notification::error(format!("Couldn’t read DBeaver there: {e}")), cx);
                }
            });
        })
        .detach();
    }
}

impl Focusable for StartView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.find.read(cx).focus_handle(cx)
    }
}

/// "PostgreSQL 15.6, local" style server text, else `host:port`.
fn server_text(row: &Row) -> String {
    match &row.sign_in {
        SignIn::Ok { server, .. } if !server.is_empty() => server.clone(),
        SignIn::Refused { server: Some(server), .. } => server.clone(),
        _ => format!("{}:{}", row.profile.host, row.profile.port),
    }
}

/// `host:port/db`, the port left out when it is the engine's own.
fn address(p: &ConnectionProfile) -> String {
    let host = if p.port == p.engine.default_port() || p.port == 0 { p.host.clone() } else { format!("{}:{}", p.host, p.port) };
    if p.database.is_empty() { host } else { format!("{host}/{}", p.database) }
}

/// "DBeaver · also ~/.pgpass · SSH via bastion".
fn sources_line(row: &Row) -> String {
    let sources = row.sources();
    let mut parts = Vec::new();
    if let Some(first) = sources.first() {
        parts.push(first.label.clone());
        if let Some(d) = &first.detail {
            parts.push(d.clone());
        }
    }
    if sources.len() > 1 {
        parts.push(format!("also {}", sources[1..].iter().map(|s| s.label.as_str()).collect::<Vec<_>>().join(", ")));
    }
    if row.profile.ssh.is_some() && !parts.iter().any(|p| p.contains("SSH")) {
        parts.push("SSH".into());
    }
    if parts.is_empty() {
        parts.push(row.profile.engine.label().to_string());
    }
    parts.join(" · ")
}

/// The status at a row's right: mark, words and their color.
fn status(row: &Row, theme: &Theme) -> (&'static str, String, Hsla) {
    match &row.sign_in {
        SignIn::Ok { user, .. } => ("✓", format!("Signs in as {user}"), theme.success),
        SignIn::Trying => ("○", "Trying sign-in…".into(), theme.muted_foreground),
        SignIn::Untried if row.found => ("", "Not tried".into(), theme.muted_foreground),
        SignIn::Untried => ("", String::new(), theme.muted_foreground),
        SignIn::NoPassword => ("–", "No password".into(), theme.muted_foreground),
        SignIn::Refused { .. } => ("✕", "Saved password refused".into(), theme.danger),
        SignIn::Unreachable { .. } => ("✕", "Can’t reach".into(), theme.warning),
        SignIn::NeedsYou { what } if what.is_empty() => ("!", "Needs you".into(), theme.warning),
        SignIn::NeedsYou { what } => ("!", what.clone(), theme.warning),
    }
}

fn env_color(env: Environment, theme: &Theme) -> Hsla {
    match env {
        Environment::Production => theme.danger,
        _ => theme.warning,
    }
}

fn row_id(prefix: &str, id: Uuid) -> ElementId {
    ElementId::Name(format!("{prefix}-{id}").into())
}

/// The two-letter engine mark on a muted square.
fn glyph(engine: Engine, theme: &Theme) -> impl IntoElement + use<> {
    div()
        .size(rems(1.75))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .bg(theme.muted)
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .child(logic::engine_glyph(engine))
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

impl StartView {
    fn render_header(&self, nothing: bool, progress: &Progress, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let subtitle = if nothing {
            "Jnana found no databases on this computer. Make one yourself: it takes a host, a user and a password."
        } else {
            "Everything Jnana found on this computer is already in it. Connect opens one; Edit changes it first."
        };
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
                        row.child(
                            Button::new("start-scan-again")
                                .outline()
                                .label("Scan again")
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

    fn render_counts(&self, rows: &[Row], progress: &Progress, theme: &Theme) -> impl IntoElement + use<> {
        let found = rows.iter().filter(|r| r.found).count();
        let saved = rows.len() - found;
        let ok = rows.iter().filter(|r| matches!(r.sign_in, SignIn::Ok { .. })).count();
        let trying = rows.iter().filter(|r| matches!(r.sign_in, SignIn::Trying)).count();
        let text = if progress.running {
            let mut t = format!("{} so far · {ok} sign in", progress.found);
            if trying > 0 {
                t.push_str(&format!(" · {trying} being tried"));
            }
            t
        } else {
            if saved == 0 { format!("{found} found · {ok} sign in") } else { format!("{saved} saved · {found} found · {ok} sign in") }
        };
        div().flex_none().text_xs().text_color(theme.muted_foreground).child(text)
    }

    fn render_row(&self, row: &Row, open: bool, cx: &mut Context<Self>) -> AnyElement {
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
                    .on_click(move |_, window, cx| open_connection_dialog(Mode::Edit(id, Some(Section::Password)), window, cx))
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
        let environment = p.environment.filter(|e| e.is_marked());
        let line = h_flex()
            .gap_3()
            .child(glyph(p.engine, &theme))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        h_flex()
                            .gap_2()
                            .min_w_0()
                            .child(div().flex_none().text_sm().font_weight(FontWeight::MEDIUM).child(p.display_name()))
                            .children(environment.map(|e| div().flex_none().text_sm().text_color(env_color(e, &theme)).child(e.label())))
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_xs()
                                    .font_family(theme.mono_font_family.clone())
                                    .text_color(theme.muted_foreground)
                                    .child(address(p)),
                            )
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
                            }),
                    )
                    .child(div().truncate().text_xs().text_color(theme.muted_foreground).child(sources_line(row))),
            )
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
            .px_2p5()
            .py_2()
            .gap_3()
            .when(row.fresh && !open, |r| r.bg(theme.info.opacity(0.06)))
            .when(open, |r| r.bg(selected_bg))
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

    /// The open row's details and actions.
    fn render_details(&self, row: &Row, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let p = &row.profile;
        let id = p.id;
        let origin = p.origin.as_ref();
        let tried = origin.and_then(|o| o.last_sign_in.as_ref()).map(|(_, at)| format!(" · tried read only {}", places::ago(*at)));
        let user = match &row.sign_in {
            SignIn::Ok { user, .. } => user.clone(),
            _ => p.user.clone(),
        };
        let password_from = row
            .sources()
            .iter()
            .find(|s| s.has_password)
            .map(|s| match &s.detail {
                Some(d) => format!("{} {d}", s.label),
                None => s.label.clone(),
            })
            .unwrap_or_else(|| if p.password.is_empty() { "None saved".into() } else { "Saved in Jnana".into() });
        let safety = format!(
            "{} · {}",
            p.environment.map(|e| e.label()).unwrap_or("No environment"),
            if p.read_only { "read only" } else { "defaults" }
        );
        let database = if p.database.is_empty() { "—".to_string() } else { p.database.clone() };
        let found = row.found;
        let imported = origin.map(|o| places::ago(o.imported_at));
        let url = p.to_url(false);
        let connect_label = if row.fix() == Fix::Password { "Enter password…" } else { "Connect" };
        v_flex()
            .pl(rems(2.5))
            .gap_3()
            .child(
                h_flex()
                    .gap_4()
                    .child(detail("Signs in as", format!("{user}{}", tried.unwrap_or_default()), &theme))
                    .child(detail("Database", database, &theme))
                    .child(detail("Server", server_text(row), &theme)),
            )
            .child(
                h_flex()
                    .gap_4()
                    .child(detail("Password from", password_from, &theme))
                    .child(detail("Safety", safety, &theme))
                    .child(match imported {
                        Some(when) => detail("Imported", when, &theme).into_any_element(),
                        None => div().flex_1().into_any_element(),
                    }),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("start-open-connect")
                            .primary()
                            .small()
                            .label(connect_label)
                            .on_click(cx.listener(move |this, _, window, cx| this.connect(id, window, cx))),
                    )
                    .child(
                        Button::new("start-open-edit")
                            .ghost()
                            .small()
                            .label("Edit…")
                            .on_click(move |_, window, cx| open_connection_dialog(Mode::Edit(id, None), window, cx)),
                    )
                    .child(
                        Button::new("start-open-duplicate")
                            .ghost()
                            .small()
                            .label("Duplicate…")
                            .on_click(move |_, window, cx| open_connection_dialog(Mode::Duplicate(id), window, cx)),
                    )
                    .child(
                        Button::new("start-open-copy")
                            .ghost()
                            .small()
                            .label("Copy connection string")
                            .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(url.clone()))),
                    )
                    .when(found, |row| {
                        row.child(
                            Button::new("start-open-forget")
                                .ghost()
                                .small()
                                .label("Forget")
                                .on_click(move |_, _, cx| {
                                    if let Some(d) = Discovery::try_global(cx) {
                                        d.update(cx, |d, cx| d.forget(id, cx));
                                    }
                                }),
                        )
                    }),
            )
    }

    fn render_list(&self, rows: &[Row], progress: &Progress, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let selected = self.selected_in(rows, cx);
        let saved = rows.iter().filter(|r| !r.found).count();
        let found = rows.len() - saved;
        let ok = rows.iter().filter(|r| r.found && matches!(r.sign_in, SignIn::Ok { .. })).count();
        let heading = |id: &'static str, title: &'static str, right: String| {
            h_flex()
                .id(id)
                .justify_between()
                .px_2p5()
                .pt_2()
                .pb_1()
                .child(div().text_xs().font_weight(FontWeight::MEDIUM).child(title))
                .child(div().text_xs().text_color(theme.muted_foreground).child(right))
        };
        let mut children: Vec<AnyElement> = Vec::new();
        let grouped = saved > 0;
        for (ix, row) in rows.iter().enumerate() {
            if grouped && ix == 0 {
                children.push(heading("start-group-saved", "Saved", "last used first".into()).into_any_element());
            }
            if grouped && ix == saved && found > 0 {
                children.push(
                    heading("start-group-found", "Found on this computer, imported", format!("{found} · {ok} sign in")).into_any_element(),
                );
            }
            children.push(self.render_row(row, selected == Some(row.profile.id), cx));
        }
        let footer = if rows.is_empty() && progress.running {
            "Nothing yet · each is in Jnana as soon as it shows up"
        } else if rows.is_empty() {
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
            .child(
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
                            .on_click(cx.listener(|this, _, window, cx| this.find_dbeaver(window, cx))),
                    ),
            )
    }

    fn render_places(&self, progress: &Progress, nothing: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let Some(discovery) = Discovery::try_global(cx) else { return div().into_any_element() };
        let first = !discovery.read(cx).has_scanned();
        let note = if progress.running && first {
            "Started by itself on first run. Only read, on this computer; nothing leaves it."
        } else if progress.running {
            "Only read, on this computer; nothing leaves it."
        } else if nothing {
            "Nothing found."
        } else {
            "Rescans only when you ask. New ones show up tinted “just found”."
        };
        v_flex()
            .id("start-places")
            .flex_none()
            .w(rems(16.5))
            .gap_2()
            .child(places::header(progress, &discovery, &theme))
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
                            .ghost()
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
        let rows = self.rows(cx);
        let any = !ProfileStore::global(cx).read(cx).profiles().is_empty();
        let nothing = !any && !progress.running;
        let main: AnyElement = if nothing {
            self.render_nothing(cx).into_any_element()
        } else {
            v_flex()
                .gap_3()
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
                        .child(self.render_counts(&rows, &progress, &theme)),
                )
                .child(self.render_list(&rows, &progress, cx))
                .into_any_element()
        };
        div()
            .id("start-view")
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
