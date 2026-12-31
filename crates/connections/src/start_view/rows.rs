//! One connection on the start view, as board `start-view` draws it: its
//! state, the words and the one button that follow from it, the row with its
//! database mark in its brand colour, and the menu behind ⋯ and right click.
//!
//! Not here: which row is lit and what connecting does (`start_view`), or
//! their order (`order.rs`).

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu};
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use gpui_kit::{
    Anchor, AnyElement, App, ClickEvent, ClipboardItem, Context, InteractiveElement as _, IntoElement, MouseButton, ParentElement as _, Role, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, WeakEntity, div, rems,
};
use jnana_db::found::SignIn;
use jnana_db::found::reach::Reach;
use jnana_db::{ConnectionProfile, Engine, EngineMark, Environment, OracleConnectBy};
use jnana_ui::intent::Intent;
use jnana_ui::system::{Caption, IconButton, ListRow, MenuRow, Tag, Tone};
use jnana_ui::{AppIcon, TWO_LINE_MARK, engine_icon, engine_mark_label, environment_color};
use uuid::Uuid;

use super::order::Standing;
use super::{StartView, TARGET};
use crate::dialog::{Mode, open_connection_dialog};
use crate::places;
use crate::profiles::group_label;

/// Where a connection stands: what its second line says and what its button
/// does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum State {
    /// Its tab is open in this window and it is connected.
    Open,
    /// Its tab is open and it is connecting.
    Connecting,
    /// Its tab is open, nothing connects it and nothing says why.
    NotConnected,
    /// Its tab is open and its session was lost.
    Lost,
    /// Its tab is open and connecting failed for another reason.
    Failed(String),
    /// Nothing to say: it works, or was never tried.
    Fine,
    /// Its server is being asked whether it answers.
    Checking,
    /// Its one sign-in try is running.
    SigningIn,
    /// Nothing answered: why, as the check said it.
    Away(String),
    NoPassword,
    Refused,
    /// Something only the user can do.
    NeedsYou(String),
    /// Its SSH tunnel asks a question that waits: the question's id, the
    /// row's line and the button's words.
    SshWaits(u64, String, &'static str),
}

/// What the window's connection is, for one with a tab open: the registry's
/// word, not the scan's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Tab {
    Connected,
    Connecting,
    Lost,
    Idle,
    /// `answers_now`: a check made since the failure found the server.
    Failed { error: String, answers_now: bool },
}

impl State {
    /// `tab`: its connection when a tab is open; `asks`: opening it would
    /// ask for a password.
    pub fn of(tab: Option<&Tab>, reach: &Reach, sign_in: &SignIn, asks: bool) -> Self {
        match tab {
            Some(Tab::Connected) => State::Open,
            Some(Tab::Connecting) => State::Connecting,
            Some(Tab::Lost) => State::Lost,
            Some(Tab::Idle) if asks => State::NoPassword,
            Some(Tab::Idle) => State::NotConnected,
            Some(Tab::Failed { error, answers_now }) => {
                let first = error.lines().next().unwrap_or_default().trim_end_matches('.').to_string();
                if jnana_ui::status::is_not_answering(error) {
                    if *answers_now { State::NotConnected } else { State::Away(first) }
                } else if jnana_ui::status::is_refused_sign_in(error) && !jnana_ui::status::no_password_mends(error) {
                    State::Refused
                } else if asks {
                    State::NoPassword
                } else {
                    State::Failed(first)
                }
            }
            None => match (reach, sign_in) {
                (Reach::NotAnswering { detail, .. }, _) => State::Away(detail.clone()),
                (_, SignIn::Trying) => State::SigningIn,
                (_, SignIn::NoPassword) => State::NoPassword,
                (_, SignIn::Refused { .. }) => State::Refused,
                (_, SignIn::NeedsYou { what }) => State::NeedsYou(what.clone()),
                // A row asks for the password when opening it would.
                _ if asks => State::NoPassword,
                (Reach::Checking, _) => State::Checking,
                (Reach::Answering, _) => State::Fine,
            },
        }
    }

    /// The one thing to do with the row.
    pub fn action(&self) -> Option<&'static str> {
        match self {
            State::Open | State::Connecting => Some("Go to tab"),
            State::Fine | State::Checking | State::NotConnected => Some("Connect"),
            State::SigningIn => None,
            State::Lost => Some("Reconnect"),
            State::Away(_) => Some("Check again"),
            State::NoPassword | State::Refused => Some("Enter password…"),
            State::NeedsYou(_) | State::Failed(_) => Some("Edit…"),
            State::SshWaits(_, _, button) => Some(button),
        }
    }

    pub fn trouble(&self) -> bool {
        matches!(self, State::Lost | State::Failed(_) | State::Away(_) | State::NoPassword | State::Refused | State::NeedsYou(_) | State::SshWaits(..))
    }
}

/// One connection, as the page shows it.
pub(super) struct Row {
    pub profile: ConnectionProfile,
    pub state: State,
    /// Its tab is open in this window.
    pub open: bool,
    /// Saved for the first time by this run's scan.
    pub new: bool,
    /// The server said it is MariaDB.
    pub mariadb: bool,
}

/// `host`, with the port when it isn't the engine's own.
fn host_label(p: &ConnectionProfile) -> String {
    if p.port == p.engine.default_port() || p.port == 0 { p.host.clone() } else { format!("{}:{}", p.host, p.port) }
}

impl Row {
    fn mark(&self) -> EngineMark {
        match self.profile.mark() {
            EngineMark::MySql if self.mariadb => EngineMark::MariaDb,
            mark => mark,
        }
    }

    /// Names, groups, hosts, databases and users.
    pub fn matches(&self, needle: &str) -> bool {
        if needle.is_empty() {
            return true;
        }
        let p = &self.profile;
        let hay = format!("{} {} {} {} {}", p.display_name(), p.group.as_deref().map(group_label).unwrap_or_default(), p.host, p.database, p.user)
            .to_lowercase();
        needle.split_whitespace().all(|w| hay.contains(w))
    }

    /// A connection the search found, never opened, that keeps no password:
    /// nothing has gone wrong, it just asks when it is opened.
    fn never_asked(&self) -> bool {
        self.state == State::NoPassword && !self.open && self.profile.origin.is_some() && self.profile.last_used.is_none()
    }

    pub fn standing(&self) -> Standing {
        Standing { trouble: self.state.trouble() && !self.never_asked(), new: self.new, used: self.profile.last_used }
    }

    /// Where it connects and, once used, when.
    fn address(&self) -> String {
        let p = &self.profile;
        let host = host_label(p);
        let mut line = if p.database.is_empty() { host } else { format!("{host}/{}", p.database) };
        if p.ssh.is_some() {
            line.push_str(" over SSH");
        }
        line
    }

    /// Where nothing answered, as words, and whether that is this computer.
    /// Never reads a file (a TNS alias is said by its name): rows are drawn
    /// often.
    fn target(&self) -> (String, bool) {
        let p = &self.profile;
        let at = |host: &str, port: u16| (format!("{host}:{port}"), crate::discovery::is_local(host));
        if let Some(hop) = p.ssh.as_ref().and_then(|ssh| ssh.hops().into_iter().next()) {
            return at(&hop.host, hop.port);
        }
        if let OracleConnectBy::Tns(alias) = &p.engine_settings.oracle.connect_by
            && p.engine == Engine::Oracle
        {
            return (alias.clone(), false);
        }
        at(&p.host, p.port)
    }

    /// The second line and its tone.
    pub fn line(&self) -> (Tone, String) {
        let p = &self.profile;
        let mut plain = self.address();
        if let Some(at) = p.last_used {
            plain.push_str(&format!(", used {}", places::ago(at)));
        }
        // With a tab open, trouble says first that there is no connection.
        let failed = if self.open { "Couldn’t connect: " } else { "" };
        match &self.state {
            State::Open => (Tone::Muted, format!("{}, open now", self.address())),
            State::Connecting => (Tone::Muted, format!("{}, open, connecting…", self.address())),
            State::NotConnected => (Tone::Muted, format!("{}, open, not connected", self.address())),
            State::Lost => (Tone::Warning, format!("{}: the connection was lost", host_label(p))),
            State::Failed(why) => (Tone::Warning, format!("Couldn’t connect: {why}")),
            State::Fine | State::SigningIn => (Tone::Muted, plain),
            State::Checking => (Tone::Muted, format!("{plain}, checking…")),
            State::Away(_) if self.open => (Tone::Warning, format!("Couldn’t connect: no answer from {}", self.target().0)),
            State::Away(detail) => {
                let (target, here) = self.target();
                let text = if detail != "Connection refused" {
                    format!("{target}: {detail}.")
                } else if here {
                    format!("Nothing answers on {target}. The server is probably stopped.")
                } else {
                    format!("Nothing answers on {target}.")
                };
                (Tone::Warning, text)
            }
            State::NoPassword if self.open => (Tone::Warning, format!("Not connected: {} asks for the password", host_label(p))),
            State::NoPassword => (if self.never_asked() { Tone::Muted } else { Tone::Warning }, format!("{} needs a password", host_label(p))),
            State::Refused => (Tone::Danger, format!("{failed}{} refused the password", host_label(p))),
            // The server's words aren't kept over a restart: how to get them.
            State::NeedsYou(what) if what.is_empty() => {
                (Tone::Warning, format!("Signing in to {} didn’t work. Edit…, then Test, says why.", host_label(p)))
            }
            State::NeedsYou(what) => (Tone::Warning, format!("{}: {what}", host_label(p))),
            State::SshWaits(_, line, _) => (Tone::Warning, line.clone()),
        }
    }
}

/// The id of a part of a row.
fn key(id: &SharedString, part: &str) -> SharedString {
    format!("{id}-{part}").into()
}

/// What a row's menu adds to the usual items.
#[derive(Clone, Copy)]
struct Extra {
    /// Its tab is open and the button does something else.
    tab: bool,
    /// Its server didn't answer.
    anyway: bool,
}

/// The menu of connection `id`.
fn menu(menu: PopupMenu, view: &WeakEntity<StartView>, id: Uuid, extra: Extra, cx: &App) -> PopupMenu {
    let (connect, go) = (view.clone(), view.clone());
    let mut menu = menu
        .item(
            MenuRow::new("start-menu-edit", "Edit…")
                .on_click(move |_, window, cx| open_connection_dialog(Mode::Edit(id, None), window, cx))
                .into_item(cx),
        )
        .item(
            MenuRow::new("start-menu-copy", "Copy connection string")
                .on_click(move |_, _, cx| {
                    let url = crate::ProfileStore::global(cx).read(cx).profile(id).map(|p| p.to_url(false));
                    if let Some(url) = url {
                        cx.write_to_clipboard(ClipboardItem::new_string(url));
                    }
                })
                .into_item(cx),
        )
        .item(
            MenuRow::new("start-menu-duplicate", "Duplicate…")
                .on_click(move |_, window, cx| open_connection_dialog(Mode::Duplicate(id), window, cx))
                .into_item(cx),
        )
        .item(
            MenuRow::new("start-menu-move", "Move to group…")
                .on_click(move |_, window, cx| crate::groups_ui::open_move_to_group(id, window, cx))
                .into_item(cx),
        );
    if extra.tab {
        menu = menu.item(
            MenuRow::new("start-menu-tab", "Go to tab")
                .on_click(move |_, _, cx| {
                    _ = go.update(cx, |_, cx| cx.emit(Intent::OpenConnection(id)));
                })
                .into_item(cx),
        );
    }
    if extra.anyway {
        menu = menu.item(
            MenuRow::new("start-menu-anyway", "Connect anyway")
                .on_click(move |_, window, cx| {
                    _ = connect.update(cx, |this, cx| this.connect(id, window, cx));
                })
                .into_item(cx),
        );
    }
    menu.separator().item(
        MenuRow::new("start-menu-delete", "Delete…")
            .danger()
            .on_click(move |_, window, cx| crate::dialog::confirm_delete_connection(id, window, cx))
            .into_item(cx),
    )
}

/// The row: its mark, name and second line, then its one button. The lit
/// row's button is filled, and ⋯ stands after it; every other row keeps that
/// place empty, so the buttons end on one line. `tag`: say it is new (only
/// among older ones).
pub(super) fn row(row: &Row, lit: bool, tag: bool, menu_open: bool, cx: &mut Context<StartView>) -> AnyElement {
    let id = row.profile.id;
    let name = SharedString::from(row.profile.display_name());
    let row_id = SharedString::from(format!("start-row-{id}"));
    let (tone, text) = row.line();
    let mark = row.mark();
    // Colour never stands alone: the mark is named for its database.
    let mark = div()
        .id(key(&row_id, "database"))
        .test_support()
        .role(Role::Image)
        .aria_label(engine_mark_label(mark))
        .flex_none()
        .child(engine_icon(mark, cx).size(TWO_LINE_MARK));
    let muted = cx.theme().muted_foreground;
    let mut line = ListRow::new(row_id.clone(), name.clone())
        .selected(lit)
        // Beside both lines, as in the connection header.
        .leading(mark)
        .summary(tone, text)
        .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
            if e.click_count() > 1 {
                this.connect(id, window, cx);
            } else {
                this.select(id, cx);
            }
        }));
    // Said only when it is Production or Staging, as in the panel.
    if let Some(env) = row.profile.environment.filter(|e| matches!(e, Environment::Production | Environment::Staging)) {
        let word = div().id(key(&row_id, "env")).test_support().role(Role::Label).aria_label(env.label()).flex_none().text_xs();
        line = line.after_title(word.text_color(environment_color(env, cx.theme())).child(env.label()));
    }
    if tag {
        line = line.trailing(Tag::new("New").tone(Tone::Info));
    }
    line = match row.state.action() {
        Some(label) => {
            let state = row.state.clone();
            let button = Button::new(key(&row_id, "go"))
                .small()
                .h(rems(TARGET))
                .label(label)
                .accessibility_label(format!("{name}: {label}"))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    this.act(id, &state, window, cx);
                }));
            line.trailing(match (lit, &row.state) {
                (true, _) => button.primary(),
                // Connect is on nearly every row: said quietly until lit.
                (false, State::Fine | State::Checking) => button.ghost().text_color(muted),
                (false, _) => button.ghost(),
            })
        }
        None => line.trailing(div().px_2().child(Caption::new(key(&row_id, "trying"), "Signing in…"))),
    };
    let view = cx.entity().downgrade();
    let extra = Extra {
        tab: row.open && row.state.action() != Some("Go to tab"),
        anyway: !row.open && matches!(row.state, State::Away(_)),
    };
    let more = lit.then(|| {
        let (view, opened) = (view.clone(), view.clone());
        IconButton::in_bar(key(&row_id, "more"), AppIcon::More, format!("More for {name}"))
            .pressed(menu_open)
            .expanded(menu_open)
            .on_menu_open_change(move |open, _, cx| {
                _ = opened.update(cx, |this, cx| this.menu_is(id, open, cx));
            })
            .dropdown_menu_with_anchor(Anchor::TopRight, move |m, _, cx| menu(m, &view, id, extra, cx))
    });
    line = line.trailing(div().flex_none().w(rems(TARGET)).children(more));
    div()
        .id(key(&row_id, "wrap"))
        .w_full()
        .on_mouse_down(MouseButton::Right, cx.listener(move |this, _, _, cx| this.select(id, cx)))
        .child(line)
        .context_menu(move |m, _, cx| menu(m, &view, id, extra, cx))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use super::*;

    fn row(state: State) -> Row {
        let mut profile = ConnectionProfile::new(Engine::Postgres);
        profile.host = "localhost".into();
        profile.database = "shop".into();
        Row { profile, state, open: false, new: false, mariadb: false }
    }

    /// With a tab open, only a connected one says "open now"; the others say
    /// why they aren't and offer what helps.
    #[test]
    fn an_open_tab_that_isnt_connected_says_why() {
        let said = |tab: Tab, asks: bool| {
            let mut r = row(State::of(Some(&tab), &Reach::Answering, &SignIn::Untried, asks));
            r.open = true;
            (r.line().1, r.state.action(), r.state.trouble())
        };
        let failed = |error: &str| Tab::Failed { error: error.into(), answers_now: false };
        assert_eq!(said(Tab::Connected, false), ("localhost/shop, open now".into(), Some("Go to tab"), false));
        assert_eq!(said(failed("password authentication failed for user \"app\""), false), ("Couldn’t connect: localhost refused the password".into(), Some("Enter password…"), true));
        assert_eq!(said(failed("Connection refused"), false), ("Couldn’t connect: no answer from localhost:5432".into(), Some("Check again"), true));
        assert_eq!(said(failed("no password was sent"), true), ("Not connected: localhost asks for the password".into(), Some("Enter password…"), true));
        assert_eq!(said(Tab::Idle, true).1, Some("Enter password…"));
        assert_eq!(said(Tab::Lost, false), ("localhost: the connection was lost".into(), Some("Reconnect"), true));
        assert_eq!(said(failed("database \"x\" does not exist"), false), ("Couldn’t connect: database \"x\" does not exist".into(), Some("Edit…"), true));
        assert_eq!(said(Tab::Failed { error: "Connection refused".into(), answers_now: true }, false).1, Some("Connect"));
    }

    #[test]
    fn each_state_has_its_words_and_its_one_button() {
        let away = Reach::NotAnswering { at: SystemTime::now(), detail: "Connection refused".into() };
        assert_eq!(State::of(None, &away, &SignIn::Untried, false), State::Away("Connection refused".into()));
        assert_eq!(State::of(None, &Reach::Answering, &SignIn::Untried, false), State::Fine);
        assert_eq!(State::of(None, &Reach::Answering, &SignIn::Untried, true), State::NoPassword);

        let untried = row(State::Fine);
        assert_eq!(untried.line().1, "localhost/shop", "untried says nothing about signing in");
        assert_eq!(untried.state.action(), Some("Connect"));
        assert_eq!(row(State::Away("Connection refused".into())).line().1, "Nothing answers on localhost:5432. The server is probably stopped.");
        assert_eq!(row(State::Away("Connection refused".into())).state.action(), Some("Check again"));
        assert_eq!(row(State::NoPassword).line().1, "localhost needs a password");
        assert_eq!(row(State::NoPassword).state.action(), Some("Enter password…"));
        assert_eq!(row(State::Refused).line().1, "localhost refused the password");
        assert_eq!(row(State::Refused).state.action(), Some("Enter password…"));
        assert_eq!(row(State::SigningIn).state.action(), None);
    }

    #[test]
    fn a_found_connection_never_opened_is_no_trouble_for_having_no_password() {
        let mut found = row(State::NoPassword);
        assert!(found.standing().trouble, "one the user made");
        found.profile.origin = Some(jnana_db::found::Origin {
            key: "k".into(),
            sources: Vec::new(),
            imported_at: SystemTime::now(),
            last_sign_in: None,
            scripts: 0,
            history: 0,
        });
        assert!(!found.standing().trouble);
        assert_eq!((found.line().0, found.state.action()), (Tone::Muted, Some("Enter password…")));
        found.profile.last_used = Some(SystemTime::now());
        assert!(found.standing().trouble && found.line().0 == Tone::Warning, "once it was opened");
    }
}
