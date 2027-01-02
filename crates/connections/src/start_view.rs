//! The start view (board `start-view`): the first page, shown beside the
//! Connections panel when no connection tab is open and when "New
//! connection…" is picked in the palette. A column with the name, the find
//! field and the connections, one of them lit with the page's one filled
//! button, and beside it the scan's log (across the foot where there is no
//! room for both); nothing found has its own two ways in.
//!
//! The view never opens a connection tab itself: it emits
//! [`jnana_ui::intent::Intent::OpenConnection`] and the shell goes there.
//!
//! The log's fold is kept here, for as long as the window: it is open while a
//! scan runs, folds to its line when the scan ends unless a place couldn't be
//! read (never by itself over open tabs), and what the user chose stays.
//!
//! Children: `head.rs` (title), `scan_log.rs` (the scan and its places),
//! `rows.rs` (one row, its state, words and menu), `order.rs` (the order and
//! when it is taken), `trouble.rs` (what is told of connections that couldn't
//! be read or saved).
//!
//! Not here: scanning and signing in (`crate::discovery`), and when the page
//! shows over open tabs (the shell's `workspace/start_page.rs`).

mod head;
mod order;
mod rows;
mod scan_log;
mod trouble;

pub use trouble::{status_words, trouble_count};

use gpui_kit::base::ElementExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Icon, Sizable as _,
    button::{Button, ButtonVariants as _},
    h_flex,
    input::{Escape, Input, InputEvent, InputState},
    label::Label,
    v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, EntityId, EventEmitter, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Render, StatefulInteractiveElement as _, Styled as _, Subscription, TestSupportExt as _, Window, actions, div, rems,
};
use jnana_db::ConnectionProfile;
use jnana_db::found::SignIn;
use jnana_db::found::reach::Reach;
use jnana_ui::AppIcon;
use jnana_ui::intent::Intent;
use jnana_ui::system::{Caption, MarkColumn};
use uuid::Uuid;

use self::order::{Order, Standing};
use self::rows::{Row, State, Tab};
use crate::model::{ConnStatus, ConnectionRegistry};
use crate::dialog::{Entry, Mode, logic, open_connection_dialog, open_with};
use crate::discovery::Discovery;
use crate::places;
use crate::profiles::ProfileStore;
use crate::typed::{Field, Typed, looks_like_one, read_typed};

actions!(connect_start, [
    /// Select the row above in the start view's list.
    SelectPrevRow,
    /// Select the row below in the start view's list.
    SelectNextRow
]);

const CONTEXT: &str = "ConnectStart";

/// The page's column (rem): 660 px.
const COLUMN: f32 = 44.;
/// The room between the list and the log (rem).
const BETWEEN: f32 = 2.;
/// The narrowest pane with room for the list and the log side by side (rem):
/// about 990 px.
const WIDE: f32 = 66.;
/// A button, and the place of ⋯ at a row's end (rem): 24 px.
const TARGET: f32 = 1.6;

/// What the start view and the New connection dialog say while looking is
/// switched off for this run (`JNANA_NO_DISCOVERY`).
pub(crate) const LOOKING_OFF: &str = "Looking for databases on this computer is off for this run.";
/// The dialog's way on when nothing was looked for or found.
pub(crate) const MAKE_ONE: &str = "Make one yourself: it takes a host, a user and a password.";

/// The two ways in, when nothing was looked for.
const WAYS: &str = "Paste a connection string, or fill in the details yourself.";

/// The search ran and found nothing: what to do.
const NONE_FOUND: &str = "No databases found on this computer. Jnana opens databases that are already running. Start one and look again, or paste the address you were given.";

/// Where the rows will be, while the first of them is still to come.
const FOUND_HERE: &str = "Databases found on this computer appear here.";

/// ↑ and ↓ move the list's selection while the find field has focus (a
/// one-line input passes them on).
pub(crate) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        jnana_ui::actions::key_binding("up", Box::new(SelectPrevRow), Some(CONTEXT), cx),
        jnana_ui::actions::key_binding("down", Box::new(SelectNextRow), Some(CONTEXT), cx),
    ]);
}

/// The start view. One per window, kept by the shell.
pub struct StartView {
    find: Entity<InputState>,
    /// The field when there is nothing to find yet.
    paste: Entity<InputState>,
    paste_error: Option<String>,
    selected: Option<Uuid>,
    /// The row whose ⋯ menu is open.
    menu: Option<Uuid>,
    /// Connections with a tab open in the window, as the shell says.
    open: Vec<Uuid>,
    order: Order,
    /// How long each field's text was at its last change, to know a paste.
    lengths: std::collections::HashMap<EntityId, usize>,
    /// The pane's width as last drawn, and whether the log stood beside.
    width: Option<Pixels>,
    wide_drawn: bool,
    /// What the user last chose for the log beside the first page.
    log_kept: Option<bool>,
    /// The same over open tabs or at the foot.
    log_here: Option<bool>,
    /// The scans of this run: only one of them can leave the log open.
    scans: u32,
    _subscriptions: Vec<Subscription>,
}

impl EventEmitter<Intent> for StartView {}

impl StartView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let find = cx.new(|cx| InputState::new(window, cx).placeholder("Find a connection, or paste a connection string"));
        let paste = cx.new(|cx| InputState::new(window, cx).placeholder("Paste a connection string, such as postgres://user@host/db"));
        let mut subscriptions = vec![
            cx.subscribe_in(&find, window, |this, input, event: &InputEvent, window, cx| this.on_input(input, event, window, cx)),
            cx.subscribe_in(&paste, window, |this, input, event: &InputEvent, window, cx| this.on_input(input, event, window, cx)),
            cx.observe(&ProfileStore::global(cx), |_, _, cx| cx.notify()),
            cx.observe(&ConnectionRegistry::global(cx), |_, _, cx| cx.notify()),
        ];
        if let Some(discovery) = Discovery::try_global(cx) {
            subscriptions.push(cx.observe(&discovery, |_, _, cx| cx.notify()));
        }
        if let Some(asks) = crate::ssh_asks::SshAsks::try_global(cx) {
            subscriptions.push(cx.observe(&asks, |_, _, cx| cx.notify()));
        }
        Self {
            find,
            paste,
            paste_error: None,
            selected: None,
            menu: None,
            open: Vec::new(),
            order: Order::default(),
            lengths: Default::default(),
            width: None,
            wide_drawn: true,
            log_kept: None,
            log_here: None,
            scans: 0,
            _subscriptions: subscriptions,
        }
    }

    /// The page comes into sight again: the order is taken afresh, nothing
    /// is typed and no row was picked.
    pub fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.order.reset();
        self.selected = None;
        self.menu = None;
        self.paste_error = None;
        self.lengths.clear();
        for input in [&self.find, &self.paste] {
            input.update(cx, |s, cx| {
                s.set_value("", window, cx);
                s.set_masked(false, window, cx);
            });
        }
        cx.notify();
    }

    /// The connections with a tab open: their rows say so and go to them.
    pub fn set_open(&mut self, open: Vec<Uuid>, cx: &mut Context<Self>) {
        if self.open != open {
            self.open = open;
            cx.notify();
        }
    }

    /// Empties a field; set_value clears the undo history, so its mask can
    /// come off.
    fn clear(&mut self, input: &Entity<InputState>, window: &mut Window, cx: &mut Context<Self>) {
        self.lengths.remove(&input.entity_id());
        input.update(cx, |s, cx| {
            s.set_value("", window, cx);
            s.set_masked(false, window, cx);
        });
    }

    /// The page draws one of its two fields: the paste field while it is
    /// empty, else the find field. When a connection arrives (or the last one
    /// goes) under the user's typing, the keys and what is typed so far move
    /// to the one drawn, so no letter is lost.
    fn keep_typing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (drawn, gone) = if Self::nothing(cx) { (self.paste.clone(), self.find.clone()) } else { (self.find.clone(), self.paste.clone()) };
        if !gone.focus_handle(cx).is_focused(window) {
            return;
        }
        let typed = gone.read(cx).value().to_string();
        if !typed.is_empty() {
            self.clear(&gone, window, cx);
            self.lengths.insert(drawn.entity_id(), typed.chars().count());
            // Masked first where either field would mask it.
            let secret = logic::may_hold_secret(&typed) || logic::find_may_hold_secret(&typed);
            drawn.update(cx, |s, cx| {
                s.set_masked(secret, window, cx);
                s.set_value(typed, window, cx);
            });
        }
        drawn.focus_handle(cx).focus(window, cx);
    }

    /// A readable connection string pasted into either field, or typed and
    /// entered, opens the New connection form with it; Enter on anything
    /// else connects the lit row. A field holding what could be a password
    /// is masked.
    fn on_input(&mut self, input: &Entity<InputState>, event: &InputEvent, window: &mut Window, cx: &mut Context<Self>) {
        let text = input.read(cx).value().to_string();
        match event {
            InputEvent::Change => {
                self.paste_error = None;
                if !text.is_empty() {
                    self.order.touch();
                }
                let looks_like_one = looks_like_one(&text);
                let before = self.lengths.insert(input.entity_id(), text.chars().count()).unwrap_or(0);
                // The find field also searches names and "host:port": it has
                // its own, narrower test.
                let secret = if input == &self.paste { logic::may_hold_secret(&text) } else { logic::find_may_hold_secret(&text) };
                if secret {
                    input.update(cx, |s, cx| s.set_masked(true, window, cx));
                } else if text.is_empty() {
                    self.clear(input, window, cx);
                }
                // A paste is read at once; what is typed waits for Enter.
                if looks_like_one
                    && logic::is_paste(cx.read_from_clipboard().and_then(|c| c.text()).as_deref(), &text, before)
                    && let Ok(parsed) = crate::core_api::connection_string(&text)
                {
                    self.clear(input, window, cx);
                    // Phase 15d: a string for a saved connection selects
                    // its row instead of starting a draft.
                    match saved_for(&parsed, cx) {
                        Some(id) => self.select(id, cx),
                        None => {
                            open_with(Mode::New, Entry::Pasted(parsed), false, window, cx);
                        }
                    }
                }
                cx.notify();
            }
            // ⌘↵ and ⌃↵ run statements elsewhere: they do nothing here.
            InputEvent::PressEnter { secondary: false, .. } => {
                let field = if input == &self.paste { Field::Address } else { Field::Search { matches: !self.visible(cx).is_empty() } };
                match read_typed(&text, field) {
                    Typed::Address(address) => {
                        self.clear(input, window, cx);
                        address.open(true, window, cx);
                    }
                    // An address that can't be read says why: ↵ on one never
                    // connects the lit row instead.
                    Typed::Unreadable(why) => {
                        self.paste_error = Some(why);
                        cx.notify();
                    }
                    Typed::Search => {
                        if let Some(id) = self.lit(&self.visible(cx)).filter(|_| input != &self.paste) {
                            self.connect(id, window, cx);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// Every connection, in the saved order.
    fn all_rows(&self, cx: &App) -> Vec<Row> {
        let discovery = Discovery::try_global(cx);
        let discovery = discovery.as_ref().map(|d| d.read(cx));
        ProfileStore::global(cx)
            .read(cx)
            .profiles()
            .iter()
            .map(|p| {
                let sign_in = discovery.map(|d| d.sign_in(p.id)).unwrap_or(SignIn::Untried);
                let reach = discovery.map(|d| d.reach(p.id)).unwrap_or(Reach::Answering);
                let mariadb = matches!(&sign_in, SignIn::Ok { server, .. } if server.contains("MariaDB"))
                    || matches!(&sign_in, SignIn::Refused { server: Some(server), .. } if server.contains("MariaDB"));
                // A row with a tab says what the window's connection is, not
                // what the scan once found.
                let open = self.open.contains(&p.id);
                let tab = open.then(|| {
                    let registry = ConnectionRegistry::global(cx).read(cx);
                    if registry.connection_lost(p.id) {
                        return Tab::Lost;
                    }
                    match registry.status(p.id) {
                        ConnStatus::Connected => Tab::Connected,
                        ConnStatus::Connecting => Tab::Connecting,
                        ConnStatus::Idle => Tab::Idle,
                        ConnStatus::Failed(error) => {
                            let checked = discovery.and_then(|d| d.knocked_at(p.id));
                            let answers_now = reach == Reach::Answering && checked.zip(registry.failed_at(p.id)).is_some_and(|(checked, failed)| checked > failed);
                            Tab::Failed { error, answers_now }
                        }
                    }
                });
                let asks = crate::password_prompt::needs_password(p.id, cx);
                let state = State::of(tab.as_ref(), &reach, &sign_in, asks);
                // A question of its SSH tunnel comes before all else said.
                let state = match crate::ssh_asks::SshAsks::try_global(cx).and_then(|asks| asks.read(cx).of_profile(p.id).cloned()) {
                    Some(w) => State::SshWaits(w.id, crate::ssh_asks::row_words(&w), crate::ssh_asks::button_words(&w)),
                    None => state,
                };
                Row {
                    profile: p.clone(),
                    state,
                    open,
                    new: p.last_used.is_none() && discovery.is_some_and(|d| d.is_new(p.id)),
                    mariadb,
                }
            })
            .collect()
    }

    /// The rows listed: what the find field matches, in the page's order.
    fn visible(&self, cx: &App) -> Vec<Row> {
        self.arranged(self.all_rows(cx), cx)
    }

    fn arranged(&self, all: Vec<Row>, cx: &App) -> Vec<Row> {
        let needle = self.find.read(cx).value().trim().to_lowercase();
        let mut rows: Vec<Row> = all.into_iter().filter(|r| r.matches(&needle)).collect();
        rows.sort_by_key(|r| self.order.place(r.profile.id));
        rows
    }

    /// The one lit row: the selected one, else the first.
    fn lit(&self, rows: &[Row]) -> Option<Uuid> {
        self.selected.filter(|id| rows.iter().any(|r| r.profile.id == *id)).or_else(|| rows.first().map(|r| r.profile.id))
    }

    fn move_selection(&mut self, by: isize, cx: &mut Context<Self>) {
        let rows = self.visible(cx);
        if rows.is_empty() {
            return;
        }
        let current = self.lit(&rows).and_then(|id| rows.iter().position(|r| r.profile.id == id)).unwrap_or(0);
        let next = (current as isize + by).clamp(0, rows.len() as isize - 1) as usize;
        self.select(rows[next].profile.id, cx);
    }

    fn select_prev(&mut self, _: &SelectPrevRow, _: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(-1, cx);
    }

    fn select_next(&mut self, _: &SelectNextRow, _: &mut Window, cx: &mut Context<Self>) {
        self.move_selection(1, cx);
    }

    /// Esc empties a find field first; on an empty one it is the shell's.
    fn clear_find(&mut self, _: &Escape, window: &mut Window, cx: &mut Context<Self>) {
        if !self.find.read(cx).value().is_empty() {
            let find = self.find.clone();
            self.clear(&find, window, cx);
            cx.stop_propagation();
            cx.notify();
        }
    }

    /// Connect: opens the connection's tab (or goes to it), or, after a
    /// refused password or with none kept, asks for the password first.
    pub fn connect(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let refused = !self.open.contains(&id) && Discovery::try_global(cx).is_some_and(|d| matches!(d.read(cx).sign_in(id), SignIn::Refused { .. }));
        if refused || crate::password_prompt::needs_password(id, cx) {
            crate::password_prompt::enter_password(id, window, cx);
        } else {
            ConnectionRegistry::global(cx).read(cx).send_again(id);
            cx.emit(Intent::OpenConnection(id));
        }
    }

    /// A row's one button.
    fn act(&mut self, id: Uuid, state: &State, window: &mut Window, cx: &mut Context<Self>) {
        self.select(id, cx);
        match state {
            State::Open | State::Connecting => cx.emit(Intent::OpenConnection(id)),
            State::Fine | State::Checking | State::NotConnected => self.connect(id, window, cx),
            State::SigningIn => {}
            State::Lost => {
                ConnectionRegistry::global(cx).update(cx, |c, cx| {
                    c.reconnect(id, crate::Asked::ByPerson, cx)
                });
                cx.emit(Intent::OpenConnection(id));
            }
            // This row's server only.
            State::Away(_) => {
                if let Some(d) = Discovery::try_global(cx) {
                    d.update(cx, |d, cx| d.check_one(id, cx));
                }
            }
            State::NoPassword | State::Refused => crate::password_prompt::enter_password(id, window, cx),
            State::NeedsYou(_) | State::Failed(_) => open_connection_dialog(Mode::Edit(id, None), window, cx),
            State::SshWaits(question, ..) => crate::ssh_asks::act(*question, window, cx),
        }
    }

    /// Whether the log's places are listed: always while a scan runs; after
    /// it, what the user last chose, else only where a place couldn't be
    /// read (`unread`), and never by itself over open tabs.
    fn log_open(&self, running: bool, wide: bool, unread: bool) -> bool {
        if running {
            return true;
        }
        let choice = if wide && self.open.is_empty() { self.log_kept } else { self.log_here };
        choice.unwrap_or(self.open.is_empty() && self.scans > 0 && unread)
    }

    fn is_wide(&self, window: &Window) -> bool {
        self.width.is_none_or(|w| w >= rems(WIDE).to_pixels(window.rem_size()))
    }

    /// The chevron on the log's first line.
    fn fold_log(&mut self, open: bool, cx: &mut Context<Self>) {
        // Which of the two it was drawn from, as `log_open` reads them.
        if self.open.is_empty() && self.wide_drawn {
            self.log_kept = Some(open);
        } else {
            self.log_here = Some(open);
        }
        cx.notify();
    }

    fn select(&mut self, id: Uuid, cx: &mut Context<Self>) {
        self.order.touch();
        self.selected = Some(id);
        cx.notify();
    }

    fn menu_is(&mut self, id: Uuid, open: bool, cx: &mut Context<Self>) {
        self.order.touch();
        self.menu = open.then_some(id);
        cx.notify();
    }

    /// Nothing saved or found, and no scan that may still find some.
    fn nothing(cx: &App) -> bool {
        ProfileStore::global(cx).read(cx).profiles().is_empty() && !Discovery::try_global(cx).is_some_and(|d| d.read(cx).progress().running)
    }
}

impl Focusable for StartView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        let field = if Self::nothing(cx) { &self.paste } else { &self.find };
        field.read(cx).focus_handle(cx)
    }
}

/// The saved connection a pasted string describes (same database and user,
/// `found::same_target`), the first in saved order.
fn saved_for(parsed: &crate::core_api::ParsedConnection, cx: &App) -> Option<Uuid> {
    let mut form = ConnectionProfile::new(parsed.engine);
    parsed.apply_to(&mut form);
    ProfileStore::global(cx).read(cx).saved_match(&form, None).map(|p| p.id)
}

/// The notice's words for the first pair, and how many more there are.
fn twin_notice_text(a: &ConnectionProfile, b: &ConnectionProfile, more: usize) -> String {
    let mut text = format!("{} and {} are the same database, saved twice.", a.display_name(), b.display_name());
    match more {
        0 => {}
        1 => text.push_str(" And 1 more pair."),
        n => text.push_str(&format!(" And {n} more pairs.")),
    }
    text
}

/// A quiet button beside the words it belongs to.
fn small(id: &'static str, label: &'static str) -> Button {
    Button::new(id).ghost().xsmall().h(rems(TARGET)).label(label)
}

fn new_connection() -> Button {
    Button::new("start-new-connection").label("New connection…").on_click(|_, window, cx| open_connection_dialog(Mode::New, window, cx))
}

/// "Using DBeaver from another folder?": only when the scan could not read
/// DBeaver.
fn find_dbeaver(cx: &App) -> Option<AnyElement> {
    if !Discovery::try_global(cx).is_some_and(|d| d.read(cx).dbeaver_unread()) {
        return None;
    }
    Some(
        h_flex()
            .w_full()
            .pl(rems(0.5))
            .gap_1()
            .items_center()
            .child(Caption::new("start-dbeaver", "Using DBeaver from another folder?"))
            .child(small("start-find-dbeaver", "Find DBeaver…").on_click(|_, window, cx| crate::doors::open_import_dbeaver(window, cx)))
            .into_any_element(),
    )
}

impl StartView {
    /// The same database under two names: said under the list, with the one
    /// thing to do.
    fn saved_twice(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let store = ProfileStore::global(cx);
        let store = store.read(cx);
        let pairs = store.asking_pairs();
        let (a, b) = *pairs.first()?;
        let text = twin_notice_text(store.profile(a)?, store.profile(b)?, pairs.len() - 1);
        let compare = small("start-twin-compare","Compare…").on_click(cx.listener(move |_, _, _, cx| cx.emit(Intent::CompareConnections { a, b })));
        Some(
            h_flex()
                .id("start-twin-notice")
                .test_support()
                .w_full()
                // On the rows' mark line.
                .pl(rems(0.5))
                .gap_1()
                .items_center()
                .child(Caption::new("start-twice", text))
                .child(compare)
                .into_any_element(),
        )
    }

    /// The find field with the second way beside it, then the rows. An empty
    /// list is one a search is still filling, unless saved connections
    /// couldn't be read (`told`).
    fn render_list(&self, all: Vec<Row>, told: bool, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        // Its icon stands on the rows' mark line, its words on their name line.
        let find = Input::new(&self.find)
            .id("start-find")
            .flex_1()
            .h(rems(2.))
            .px(rems(6.5 / 15.))
            .gap_1p5()
            .prefix(MarkColumn::new(Icon::new(AppIcon::Search).small().text_color(muted)))
            .aria_label("Find a connection, or paste a connection string");
        let bar = h_flex().w_full().gap_2().items_center().child(find).child(new_connection().outline());
        // "New" is said only among older ones.
        let older = all.iter().any(|r| !r.new);
        let rows = self.arranged(all, cx);
        let lit = self.lit(&rows);
        let none_saved = ProfileStore::global(cx).read(cx).profiles().is_empty();
        let empty = rows.is_empty() && !none_saved;
        let coming = (none_saved && !told).then(|| div().pl(rems(0.5)).child(Caption::new("start-found-here", FOUND_HERE)));
        let rows: Vec<AnyElement> =
            rows.iter().map(|r| rows::row(r, lit == Some(r.profile.id), older && r.new, self.menu == Some(r.profile.id), cx)).collect();
        let list = v_flex()
            .id("start-list")
            .test_support()
            .w_full()
            .gap_px()
            .on_hover(cx.listener(|this, over: &bool, _, _| {
                if *over {
                    this.order.touch();
                }
            }))
            .children(rows);
        let danger = cx.theme().danger;
        v_flex()
            .w_full()
            .gap(rems(0.75))
            .child(bar)
            .children(self.paste_error.clone().map(|e| Label::new(e).id("start-paste-error").text_xs().text_color(danger)))
            .child(list)
            .children(coming)
            .children(empty.then(|| div().pl(rems(0.5)).child(Caption::new("start-no-match", "No connection matches."))))
            .into_any_element()
    }

    /// Nothing found: the two ways to say where the database is. Where saved
    /// connections couldn't be read (`told`), no word says there are none.
    fn render_nothing(&self, told: bool, cx: &mut Context<Self>) -> AnyElement {
        let none = (!told).then(|| {
            if crate::discovery::scanning_off() {
                format!("{LOOKING_OFF} {WAYS}")
            } else {
                NONE_FOUND.to_string()
            }
        });
        let new = if told { new_connection().outline() } else { new_connection().primary() };
        let ways = h_flex()
            .w_full()
            .gap_2()
            .items_center()
            .child(Input::new(&self.paste).id("start-paste").flex_1().h(rems(2.)).aria_label("Paste a connection string"))
            .child(new);
        let danger = cx.theme().danger;
        v_flex()
            .id("start-nothing")
            .test_support()
            .w_full()
            .gap(rems(0.75))
            .children(none.map(|none| Label::new(none).id("start-none").text_sm()))
            .child(ways)
            .children(self.paste_error.clone().map(|e| Label::new(e).id("start-paste-error").text_xs().text_color(danger)))
            .into_any_element()
    }
}

impl Render for StartView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let discovery = Discovery::try_global(cx);
        let (progress, scans, scanned, first_run, checking) = discovery.as_ref().map_or_else(Default::default, |d| {
            let d = d.read(cx);
            (d.progress().clone(), d.scans(), d.has_scanned(), d.is_first_run(), d.is_checking())
        });
        self.scans = scans;
        let all = self.all_rows(cx);
        let standings: Vec<(Uuid, Standing)> = all.iter().map(|r| (r.profile.id, r.standing())).collect();
        let busy = progress.running || checking || all.iter().any(|r| r.state == State::SigningIn);
        self.order.arrange(&standings, busy);

        let wide = self.is_wide(window);
        self.wide_drawn = wide;
        let scanned = scanned || progress.done > 0 || progress.finished_at.is_some();
        let shown = scan_log::Shown {
            progress: &progress,
            open: self.log_open(progress.running, wide, progress.places.iter().any(|p| places::outcome(p, false).came == places::Came::Unread)),
            // Said of a scan, never of a run that reads nothing.
            first: first_run && (progress.running || progress.finished_at.is_some()),
            scanned,
        };

        self.keep_typing(window, cx);
        let mut parts = vec![head::title()];
        // Over the list, because it is about the list.
        let note = trouble::note(cx);
        let told = note.is_some();
        parts.extend(note);
        if Self::nothing(cx) {
            parts.push(self.render_nothing(told, cx));
        } else {
            parts.push(self.render_list(all, told, cx));
            parts.extend(self.saved_twice(cx));
        }
        parts.extend(find_dbeaver(cx));
        // The list's column: the log coming, folding or a scan ending never
        // moves it.
        let column = v_flex().flex_1().min_w_0().max_w(rems(COLUMN)).gap(rems(1.)).children(parts);
        let body = if wide {
            div()
                .id("start-scroll")
                .size_full()
                .overflow_y_scroll()
                .child(
                    v_flex().w_full().items_center().px(rems(1.5)).pt(rems(2.5)).pb(rems(2.)).child(
                        h_flex()
                            .w_full()
                            .max_w(rems(COLUMN + BETWEEN + scan_log::LOG))
                            .items_start()
                            .gap(rems(BETWEEN))
                            .child(column)
                            .child(scan_log::beside(&shown, cx)),
                    ),
                )
                .into_any_element()
        } else {
            v_flex()
                .size_full()
                .child(
                    div()
                        .id("start-scroll")
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .overflow_y_scroll()
                        .child(v_flex().w_full().items_center().px(rems(1.5)).py(rems(1.)).child(column.w_full())),
                )
                .child(scan_log::below(&shown, cx))
                .into_any_element()
        };

        let (known, view) = (self.width, cx.entity().downgrade());
        div()
            .id("start-view")
            .test_support()
            .key_context(CONTEXT)
            .on_action(cx.listener(Self::select_prev))
            .on_action(cx.listener(Self::select_next))
            .capture_action(cx.listener(Self::clear_find))
            .size_full()
            .bg(cx.theme().background)
            .child(body)
            // Draws again only when the width changed.
            .on_prepaint(move |bounds, window, cx| {
                let width = bounds.size.width;
                if known != Some(width) {
                    window.defer(cx, move |_, cx| {
                        _ = view.update(cx, |this, cx| {
                            this.width = Some(width);
                            cx.notify();
                        });
                    });
                }
            })
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::WindowExt as _;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AnyWindowHandle, Bounds, ClipboardItem, SharedString, TestAppContext, WindowBounds, WindowOptions, px, size};
    use jnana_db::{Engine, PasswordSource};

    use super::*;

    fn open(cx: &mut TestAppContext) -> AnyWindowHandle {
        open_with_view(cx).0
    }

    fn open_with_view(cx: &mut TestAppContext) -> (AnyWindowHandle, Entity<StartView>) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            jnana_ui::init(cx);
            // No store and nothing restored: no test reaches a server or the disk.
            crate::model::init_for_test(cx);
            cx.set_reduce_motion(true);
        });
        let (handle, view) = cx.update(|cx| {
            let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(Bounds::new(Default::default(), size(px(1200.), px(800.))))), ..Default::default() };
            gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| StartView::new(window, cx))).expect("open the test window")
        });
        cx.run_until_parked();
        (handle.into(), view)
    }

    fn act(cx: &mut TestAppContext, window: AnyWindowHandle, f: impl FnOnce(&mut Window, &mut App)) {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            f(window, cx)
        })
        .unwrap();
        cx.run_until_parked();
    }

    fn dialog_is_open(cx: &mut TestAppContext, window: AnyWindowHandle) -> bool {
        cx.update_window(window, |_, window, cx| window.has_active_dialog(cx)).unwrap()
    }

    /// Typing a URL opens nothing at its first readable prefix, and its
    /// password is never in the tree; a paste opens the form at once.
    #[gpui_kit::test]
    fn only_a_paste_or_enter_opens_the_form(cx: &mut TestAppContext) {
        let window = open(cx);
        act(cx, window, |window, cx| window.click("start-paste", cx));
        for ch in "postgres://kavi:s3cret@db.example.com/shop".chars() {
            cx.simulate_input(window, &ch.to_string());
            cx.run_until_parked();
            assert!(!dialog_is_open(cx, window), "opened while typing, at {ch}");
        }
        act(cx, window, |window, _| assert_eq!(window.find("start-paste").value(), None, "masked"));
        act(cx, window, |window, cx| window.press("secondary-a", cx));
        act(cx, window, |window, cx| window.press("backspace", cx));
        cx.write_to_clipboard(ClipboardItem::new_string("postgres://kavi@db.example.com/shop".into()));
        act(cx, window, |window, cx| window.press("secondary-v", cx));
        assert!(dialog_is_open(cx, window));
    }

    /// A saved connection that keeps no password says so and asks for it.
    #[gpui_kit::test]
    fn a_row_without_a_password_offers_to_enter_one(cx: &mut TestAppContext) {
        let window = open(cx);
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.name = "Shop".into();
        p.password_source = PasswordSource::AskEachTime;
        let id = p.id;
        cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx)));
        cx.run_until_parked();
        let button = SharedString::from(format!("start-row-{id}-go"));
        act(cx, window, |window, _| assert_eq!(window.find(button.clone()).label(), Some("Shop: Enter password…")));
    }

    /// Saves a connection and returns its id.
    fn saved(cx: &mut TestAppContext, name: &str) -> Uuid {
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.name = name.into();
        p.host = "db.local".into();
        let id = p.id;
        cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx)));
        cx.run_until_parked();
        id
    }

    /// With its tab open a row says what the window's connection is: only a
    /// connected one is "open now", and Go to tab moves into the menu.
    #[gpui_kit::test]
    fn an_open_tab_that_failed_says_why_and_offers_what_helps(cx: &mut TestAppContext) {
        let (window, view) = open_with_view(cx);
        let id = saved(cx, "Shop");
        cx.update(|cx| view.update(cx, |v, cx| v.set_open(vec![id], cx)));
        let part = |name: &str| SharedString::from(format!("start-row-{id}{name}"));
        let shows = |cx: &mut TestAppContext, summary: &str, button: &str| {
            cx.run_until_parked();
            act(cx, window, |window, _| {
                assert_eq!(window.find(part("-summary")).value(), Some(summary));
                assert_eq!(window.find(part("-go")).label(), Some(format!("Shop: {button}").as_str()));
            });
        };
        let fail = |cx: &mut TestAppContext, error: &str| {
            cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.fail_for_test(id, error, std::time::SystemTime::now(), cx)));
        };
        fail(cx, "password authentication failed for user \"app\"");
        shows(cx, "Couldn’t connect: db.local refused the password", "Enter password…");
        act(cx, window, |window, cx| window.click(part("-more"), cx));
        act(cx, window, |window, _| assert!(window.try_find("start-menu-tab").is_some(), "Go to tab is in the menu"));
        act(cx, window, |window, cx| window.press("escape", cx));

        fail(cx, "Connection refused");
        shows(cx, "Couldn’t connect: no answer from db.local:5432", "Check again");

        cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |c, cx| c.simulate_session(id, cx)));
        shows(cx, "db.local/postgres, open now", "Go to tab");
    }

    /// One tab's lost session among live ones leaves the row open; the row
    /// says lost only when the whole connection is.
    #[gpui_kit::test]
    fn an_open_tabs_row_says_lost_only_for_the_whole_connection(cx: &mut TestAppContext) {
        let (window, view) = open_with_view(cx);
        let id = saved(cx, "Shop");
        cx.update(|cx| view.update(cx, |v, cx| v.set_open(vec![id], cx)));
        let part = |name: &str| SharedString::from(format!("start-row-{id}{name}"));
        let summary = |cx: &mut TestAppContext, said: &str| {
            cx.run_until_parked();
            act(cx, window, |window, _| assert_eq!(window.find(part("-summary")).value(), Some(said)));
        };
        let holder = view.entity_id();
        let registry = cx.update(|cx| ConnectionRegistry::global(cx));
        let (first, other) = cx.update(|cx| {
            registry.update(cx, |c, cx| {
                c.simulate_session(id, cx);
                (c.open_session_for_test(id, 1, None, cx), c.open_session_for_test(id, 2, Some(holder), cx))
            })
        });
        cx.update(|cx| registry.update(cx, |c, cx| c.lose_session_for_test(other, cx)));
        cx.update(|cx| {
            let c = registry.read(cx);
            assert_eq!(c.lost_sessions(id), vec![other]);
            assert!(c.session_lost(other) && !c.session_lost(first) && !c.connection_lost(id));
        });
        summary(cx, "db.local/postgres, open now");
        cx.update(|cx| registry.update(cx, |c, cx| c.lose_session_for_test(first, cx)));
        cx.update(|cx| assert!(registry.read(cx).connection_lost(id)));
        summary(cx, "db.local: the connection was lost");
        cx.update(|cx| registry.update(cx, |c, cx| c.bring_back_session_for_test(first, cx)));
        cx.update(|cx| assert!(!registry.read(cx).connection_lost(id)));
        summary(cx, "db.local/postgres, open now");
    }

    /// On an empty page the paste field has the keys; a connection found
    /// meanwhile puts the find field in its place, and no letter is lost.
    #[gpui_kit::test]
    fn typing_goes_on_when_the_first_connection_arrives(cx: &mut TestAppContext) {
        let window = open(cx);
        act(cx, window, |window, cx| window.click("start-paste", cx));
        cx.simulate_input(window, "sh");
        cx.run_until_parked();
        saved(cx, "Shop");
        act(cx, window, |window, _| assert_eq!(window.find("start-find").value(), Some("sh"), "what was typed came along"));
        cx.simulate_input(window, "op");
        cx.run_until_parked();
        act(cx, window, |window, _| {
            assert_eq!(window.find("start-find").value(), Some("shop"));
            assert_eq!(window.find("start-find").focused(), Some(true));
        });
    }

    /// What is typed into the find field is masked as soon as it could hold
    /// a password, readable string or not; names and "host:port" stay.
    #[gpui_kit::test]
    fn the_find_field_masks_what_could_hold_a_password(cx: &mut TestAppContext) {
        let window = open(cx);
        saved(cx, "Shop");
        act(cx, window, |window, cx| window.click("start-find", cx));
        let empty = |cx: &mut TestAppContext| {
            act(cx, window, |window, cx| window.press("secondary-a", cx));
            act(cx, window, |window, cx| window.press("backspace", cx));
        };
        // (text, how much of it may be read)
        for (text, open_part) in [
            ("app/s3cret@db:1521/x", 3),
            ("postgrs//kavi:s3cret@db/shop", 7),
            ("postgres:/kavi:s3cret@db", 9),
            ("kavi:s3cret", 5),
            ("mysql -ps3cret", 6),
        ] {
            for (at, ch) in text.char_indices() {
                cx.simulate_input(window, &ch.to_string());
                cx.run_until_parked();
                let typed = &text[..at + ch.len_utf8()];
                act(cx, window, |window, _| {
                    assert!(typed.len() <= open_part || window.find("start-find").value().is_none(), "{typed}");
                });
            }
            empty(cx);
        }
        for search in ["Shop", "Prod shop", "db.local:5432"] {
            for ch in search.chars() {
                cx.simulate_input(window, &ch.to_string());
                cx.run_until_parked();
            }
            act(cx, window, |window, _| assert_eq!(window.find("start-find").value(), Some(search)));
            empty(cx);
        }
    }

    /// Enter on a typed address means that address, never the lit row,
    /// whether or not it can be read.
    #[gpui_kit::test]
    fn enter_on_an_address_never_connects_the_lit_row(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        let (window, view) = open_with_view(cx);
        saved(cx, "Shop");
        let connects = std::rc::Rc::new(std::cell::Cell::new(0));
        let seen = connects.clone();
        cx.update(|cx| {
            cx.subscribe(&view, move |_, _: &Intent, _| seen.set(seen.get() + 1)).detach();
        });
        let type_in = |cx: &mut TestAppContext, text: &str| {
            act(cx, window, |window, cx| window.click("start-find", cx));
            for ch in text.chars() {
                cx.simulate_input(window, &ch.to_string());
                cx.run_until_parked();
            }
            act(cx, window, |window, cx| window.press("enter", cx));
        };
        // As when its first keys went missing.
        type_in(cx, "stgres://app@127.0.0.1:1/shop");
        assert!(!dialog_is_open(cx, window));
        act(cx, window, |window, _| assert!(window.try_find("start-paste-error").is_some(), "it says why"));
        act(cx, window, |window, cx| window.press("escape", cx));

        // With "@" and no name like it, it is an address too, and says why.
        for text in ["postgres:kavi:x@host/db", "kavi:x@db/x"] {
            type_in(cx, text);
            assert!(!dialog_is_open(cx, window), "{text}");
            act(cx, window, |window, _| assert!(window.try_find("start-paste-error").is_some(), "{text} says why"));
            act(cx, window, |window, cx| window.press("escape", cx));
        }

        type_in(cx, "postgres://app@127.0.0.1:1/shop");
        assert!(dialog_is_open(cx, window), "the form, with what was typed");
        assert_eq!(connects.get(), 0, "the lit row was never connected");
    }

    /// The user's report: a key took a tenth of a second among found
    /// connections. Typing compares no targets, however many rows there are.
    #[gpui_kit::test]
    fn ten_keys_among_200_rows_compare_no_targets(cx: &mut TestAppContext) {
        let window = open(cx);
        cx.update(|cx| {
            ProfileStore::global(cx).update(cx, |s, cx| {
                s.hold_saves();
                for n in 0..200 {
                    let mut p = ConnectionProfile::new(Engine::Postgres);
                    p.host = "db.example.com".into();
                    p.database = format!("d{n}");
                    s.save(p, cx);
                }
                s.release_saves(cx);
            })
        });
        cx.run_until_parked();
        act(cx, window, |window, cx| window.click("start-find", cx));
        let before = jnana_db::found::keys_built();
        for ch in "exampledb1".chars() {
            cx.simulate_input(window, &ch.to_string());
            cx.run_until_parked();
        }
        act(cx, window, |window, _| assert_eq!(window.find("start-find").value(), Some("exampledb1")));
        assert_eq!(jnana_db::found::keys_built(), before);
    }

    #[test]
    fn the_twin_notice_names_the_first_pair() {
        let mut a = ConnectionProfile::new(Engine::Postgres);
        a.name = "Shop".into();
        let mut b = a.clone();
        b.name = "Shop copy".into();
        assert_eq!(twin_notice_text(&a, &b, 0), "Shop and Shop copy are the same database, saved twice.");
        assert_eq!(twin_notice_text(&a, &b, 2), "Shop and Shop copy are the same database, saved twice. And 2 more pairs.");
    }
}
