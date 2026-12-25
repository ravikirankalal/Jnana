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
use jnana_db::{ConnectionProfile, EngineMark, Environment};
use jnana_ui::system::{Caption, IconButton, ListRow, MarkColumn, MenuRow, Tag, Tone};
use jnana_ui::{AppIcon, engine_icon, engine_mark_label, environment_color};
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
    /// Its tab is open in this window.
    Open,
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
}

impl State {
    pub fn of(open: bool, reach: &Reach, sign_in: &SignIn) -> Self {
        if open {
            return State::Open;
        }
        match (reach, sign_in) {
            (Reach::NotAnswering { detail, .. }, _) => State::Away(detail.clone()),
            (_, SignIn::Trying) => State::SigningIn,
            (_, SignIn::NoPassword) => State::NoPassword,
            (_, SignIn::Refused { .. }) => State::Refused,
            (_, SignIn::NeedsYou { what }) => State::NeedsYou(what.clone()),
            (Reach::Checking, _) => State::Checking,
            (Reach::Answering, _) => State::Fine,
        }
    }

    /// The one thing to do with the row.
    pub fn action(&self) -> Option<&'static str> {
        match self {
            State::Open => Some("Go to tab"),
            State::Fine | State::Checking => Some("Connect"),
            State::SigningIn => None,
            State::Away(_) => Some("Check again"),
            State::NoPassword => Some("Enter password…"),
            State::Refused | State::NeedsYou(_) => Some("Edit…"),
        }
    }

    pub fn trouble(&self) -> bool {
        matches!(self, State::Away(_) | State::NoPassword | State::Refused | State::NeedsYou(_))
    }
}

/// One connection, as the page shows it.
pub(super) struct Row {
    pub profile: ConnectionProfile,
    pub state: State,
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

    pub fn standing(&self) -> Standing {
        Standing { trouble: self.state.trouble(), new: self.new, used: self.profile.last_used }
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

    /// The second line and its tone.
    pub fn line(&self) -> (Tone, String) {
        let p = &self.profile;
        let mut plain = self.address();
        if let Some(at) = p.last_used {
            plain.push_str(&format!(", used {}", places::ago(at)));
        }
        match &self.state {
            State::Open => (Tone::Muted, format!("{}, open now", self.address())),
            State::Fine | State::SigningIn => (Tone::Muted, plain),
            State::Checking => (Tone::Muted, format!("{plain}, checking…")),
            State::Away(detail) => {
                let target = p.reach_target().map(|(h, port)| format!("{h}:{port}")).unwrap_or_else(|| self.address());
                let text = if detail != "Connection refused" {
                    format!("{target}: {detail}.")
                } else if p.reach_target().is_some_and(|(h, _)| crate::discovery::is_local(&h)) {
                    format!("Nothing answers on {target}. The server is probably stopped.")
                } else {
                    format!("Nothing answers on {target}.")
                };
                (Tone::Warning, text)
            }
            State::NoPassword => (Tone::Warning, format!("{} needs a password", host_label(p))),
            State::Refused => (Tone::Danger, format!("{} refused the password", host_label(p))),
            State::NeedsYou(what) if what.is_empty() => (Tone::Warning, format!("{} needs something from you", host_label(p))),
            State::NeedsYou(what) => (Tone::Warning, format!("{}: {what}", host_label(p))),
        }
    }
}

/// The id of a part of a row.
fn key(id: &SharedString, part: &str) -> SharedString {
    format!("{id}-{part}").into()
}

/// The menu of connection `id`. `anyway`: its server didn't answer;
/// `password`: its password was refused (the row's button is Edit…).
fn menu(menu: PopupMenu, view: &WeakEntity<StartView>, id: Uuid, anyway: bool, password: bool, cx: &App) -> PopupMenu {
    let connect = view.clone();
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
    if anyway {
        menu = menu.item(
            MenuRow::new("start-menu-anyway", "Connect anyway")
                .on_click(move |_, window, cx| {
                    _ = connect.update(cx, |this, cx| this.connect(id, window, cx));
                })
                .into_item(cx),
        );
    }
    if password {
        menu = menu.item(
            MenuRow::new("start-menu-password", "Enter password…")
                .on_click(move |_, window, cx| crate::password_prompt::enter_password(id, window, cx))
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
        .child(engine_icon(mark, cx).small());
    let muted = cx.theme().muted_foreground;
    let mut line = ListRow::new(row_id.clone(), name.clone())
        .selected(lit)
        .leading(MarkColumn::new(mark))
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
    let anyway = matches!(row.state, State::Away(_));
    let password = row.state == State::Refused;
    let more = lit.then(|| {
        let (view, opened) = (view.clone(), view.clone());
        IconButton::in_bar_end(key(&row_id, "more"), AppIcon::More, format!("More for {name}"))
            .pressed(menu_open)
            .expanded(menu_open)
            .on_menu_open_change(move |open, _, cx| {
                _ = opened.update(cx, |this, cx| this.menu_is(id, open, cx));
            })
            .dropdown_menu_with_anchor(Anchor::TopRight, move |m, _, cx| menu(m, &view, id, anyway, password, cx))
    });
    line = line.trailing(div().flex_none().w(rems(TARGET)).children(more));
    div()
        .id(key(&row_id, "wrap"))
        .w_full()
        .on_mouse_down(MouseButton::Right, cx.listener(move |this, _, _, cx| this.select(id, cx)))
        .child(line)
        .context_menu(move |m, _, cx| menu(m, &view, id, anyway, password, cx))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use jnana_db::Engine;

    use super::*;

    fn row(state: State) -> Row {
        let mut profile = ConnectionProfile::new(Engine::Postgres);
        profile.host = "localhost".into();
        profile.database = "shop".into();
        Row { profile, state, new: false, mariadb: false }
    }

    #[test]
    fn each_state_has_its_words_and_its_one_button() {
        let away = Reach::NotAnswering { at: SystemTime::now(), detail: "Connection refused".into() };
        assert_eq!(State::of(false, &away, &SignIn::Untried), State::Away("Connection refused".into()));
        assert_eq!(State::of(true, &away, &SignIn::NoPassword), State::Open, "an open one is gone to");
        assert_eq!(State::of(false, &Reach::Answering, &SignIn::Untried), State::Fine);

        let untried = row(State::Fine);
        assert_eq!(untried.line().1, "localhost/shop", "untried says nothing about signing in");
        assert_eq!(untried.state.action(), Some("Connect"));
        assert_eq!(row(State::Away("Connection refused".into())).line().1, "Nothing answers on localhost:5432. The server is probably stopped.");
        assert_eq!(row(State::Away("Connection refused".into())).state.action(), Some("Check again"));
        assert_eq!(row(State::NoPassword).line().1, "localhost needs a password");
        assert_eq!(row(State::NoPassword).state.action(), Some("Enter password…"));
        assert_eq!(row(State::Refused).line().1, "localhost refused the password");
        assert_eq!(row(State::Refused).state.action(), Some("Edit…"));
        assert_eq!(row(State::SigningIn).state.action(), None);
        assert_eq!(row(State::Open).line().1, "localhost/shop, open now");
    }
}
