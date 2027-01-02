//! Phase 21 (canvas "Jnana phase 21: tabs", boards PL, ST, BH, PR, EP;
//! docs/PHASE21.md decisions 2, 5–8, 19): the connection header at the top
//! of the left panel, above every panel's view, and the switcher under its
//! ▾.
//!
//! - Beside both lines, centred: the engine mark, twice the size of a row's.
//! - Line 1: the connection's name, its environment word (Production in red,
//!   Staging in ochre) and ▾ (in the right-edge column), which opens the
//!   switcher.
//! - Line 2 (board "connections-rows"): starts under the name; the state
//!   dot stands in the right-edge column under the ▾. While connected it
//!   gives the URL (user, host, port, database) and no word: the green dot
//!   says it. Otherwise: what the user should know about the current connection, one
//!   thing at a time (waiting for you, then an open transaction, then the
//!   agent holding it with Release, then the session's state with Retry or
//!   Connect), and at its end "1 other needs you" when another connection
//!   waits for the user; a click switches there.
//! - The switcher: the connected connections first (tab count, live marks),
//!   then recent ones, All connections… and New connection…, then the
//!   current connection's own commands (what the connection tab's menu had:
//!   New terminal here, Edit, Duplicate, Reconnect, End session, keep tabs,
//!   and last, apart, Close connection). Each connected row ends in its ✕.
//!
//! Switching swaps the bar to that connection's tabs and brings back its
//! last front tab; nothing is cancelled (running queries, open transactions
//! and pending cards stay as they were).

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::InputState;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Context, DismissEvent, Entity, Focusable as _, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, WeakEntity, Window, div, prelude::FluentBuilder as _,
    rems,
};
use crate::agents::wait_notify::{Wait, WaitKind};
use gpui_kit::EntityId;
use jnana_connections::{ConnStatus, ConnectionRegistry, ProfileStore, SessionKey};
use std::time::Duration;
use jnana_db::Environment;
use jnana_query::txn;
use jnana_ui::actions::{NewConnection, ShowConnectionsView};
use jnana_ui::status::{ConnAction, ConnState, ConnWord};
use jnana_ui::system::{IconButton, MarkColumn};

use super::conn_line::{Extra, Facts, SHORT_PANEL, SwitcherLine, Target, switcher_line};
use jnana_ui::{AgentMark, AppIcon, MarkKind, StateMark, environment_word};
use std::cell::RefCell;
use std::rc::Rc;
use uuid::Uuid;

use super::{ShellCommand, Workspace, connection};

/// How many saved connections the switcher lists under Recent.
const RECENT: usize = 5;
/// How often the open switcher looks for changed marks and tab counts.
const SWITCHER_REFRESH_MS: u64 = 400;

/// One connected connection as the switcher lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct SwitcherRow {
    pub id: Uuid,
    pub name: String,
    /// "Production", "Staging" (marked environments only).
    pub environment: Option<&'static str>,
    /// Its tabs: query and terminal tabs.
    pub tabs: usize,
    pub current: bool,
    /// It waits for the user (an agent's write or Commit, a Commit bar).
    pub needs_you: bool,
    /// A transaction is open on one of its sessions.
    pub open_txn: bool,
    /// A statement runs in one of its tabs.
    pub running: bool,
    /// Its place for ⌃⌘1–9 (the first nine).
    pub number: Option<usize>,
    /// The agent holding it, by its shown name (the bare violet bot).
    pub agent: Option<String>,
    /// QA Run 12: its state when it isn't connected ("Can’t connect",
    /// "Not connected"): such a row sits under "Not connected", never
    /// under "Connected". `None` while connected or connecting.
    pub down: Option<ConnWord>,
}

/// A switcher row's state word when its connection isn't connected (QA
/// Run 12: Dead and Hang sat under "Connected"). Connected, connecting,
/// reconnecting and lost sessions (the connection still up) are
/// "connected".
fn down_word(state: &jnana_ui::status::ConnState) -> Option<ConnWord> {
    use jnana_ui::status::ConnState;
    match state {
        ConnState::Connected | ConnState::Connecting | ConnState::Reconnecting | ConnState::Lost => None,
        s => Some(s.word()),
    }
}

/// The hint for ⌃⌘N: "⌃⌘3" on macOS, "Ctrl+Alt+3" elsewhere.
fn connection_key_hint(n: usize) -> String {
    if cfg!(target_os = "macos") { format!("\u{2303}\u{2318}{n}") } else { format!("Ctrl+Alt+{n}") }
}

/// "1 other needs you", "2 others need you"; "1 other", "2 others" in a
/// narrow panel (decision 16).
pub(super) fn others_words(n: usize, narrow: bool) -> String {
    match (n, narrow) {
        (1, false) => "1 other needs you".into(),
        (n, false) => format!("{n} others need you"),
        (1, true) => "1 other".into(),
        (n, true) => format!("{n} others"),
    }
}

/// Whether the left panel is narrow now.
pub(super) fn narrow_panel(cx: &App) -> bool {
    jnana_ui::PaneLayout::global(cx).is_sidebar_narrow()
}

/// "2:14" for an open transaction's time left before its rollback.
fn clock(left: std::time::Duration) -> String {
    let s = left.as_secs();
    format!("{}:{:02}", s / 60, s % 60)
}

/// What leads line 2 (board LN): the pause mark only when someone waits
/// for your decision, the ring for a transaction nobody waits on.
enum Lead {
    /// An agent waits for your OK (LN3), your Commit (LN4), or a dialog.
    Waits { kind: WaitKind, agent: String },
    /// Your own transaction (LN2, LN5): its session, how long it has been
    /// open, its writes ("1 write").
    Yours { key: Option<SessionKey>, open: Option<Duration>, writes: Option<String> },
    /// The agent's own transaction in its terminal (LN6).
    AgentTxn { tab: EntityId, agent: String, open: Option<Duration> },
}

/// A wait's words (LN3, LN4, LN7): the agent's name (none when narrow or
/// beside "1 other"), the words after it, and the full words for
/// assistive technology. Narrow says "Waiting", the bot after it.
fn wait_words(kind: WaitKind, agent: &str, narrow: bool, short: bool) -> (Option<String>, String, String) {
    // The same words as the place a click lands: the card's Allow is your
    // OK, the Commit bar's Commit or Roll back is your Commit.
    let what = match kind {
        WaitKind::Ok => "your OK",
        WaitKind::Commit => "your Commit",
        WaitKind::Dialog => "you",
    };
    let aria = format!("{agent} waits for {what}");
    if narrow {
        (None, "Waiting".into(), aria)
    } else if short {
        (None, format!("Waits for {what}"), aria)
    } else {
        (Some(agent.to_string()), format!("waits for {what}"), aria)
    }
}

/// Your transaction's words (LN2): "Transaction open 2:14 · 1 write",
/// narrow "Txn open 2:14"; and the full words.
fn own_txn_words(open: Option<Duration>, writes: Option<&str>, narrow: bool) -> (String, String) {
    let time = open.map(|o| format!(" {}", clock(o))).unwrap_or_default();
    let full = match writes {
        Some(w) => format!("Transaction open{time} · {w}"),
        None => format!("Transaction open{time}"),
    };
    let shown = if narrow { format!("Txn open{time}") } else { full.clone() };
    (shown, full)
}

/// The agent's own transaction's words (LN6): its name and "Transaction
/// open 0:12", narrow no name and "Txn 0:12"; and the full words.
fn agent_txn_words(agent: &str, open: Option<Duration>, narrow: bool) -> (Option<String>, String, String) {
    let time = open.map(|o| format!(" {}", clock(o))).unwrap_or_default();
    let full = format!("Transaction open{time}");
    let aria = format!("{agent} \u{00B7} {full}");
    if narrow {
        let short = if open.is_some() { format!("Txn{time}") } else { "Txn open".to_string() };
        (None, short, aria)
    } else {
        (Some(agent.to_string()), full, aria)
    }
}

impl Workspace {
    /// What leads line 2 for `id` (board LN): an agent's wait, else your
    /// own transaction, else the agent's own; `None`: the connection's
    /// state.
    fn line2_lead(&self, id: Uuid, waits: &[Wait], cx: &App) -> Option<Lead> {
        let rank = |k: WaitKind| match k {
            WaitKind::Ok => 0,
            WaitKind::Commit => 1,
            WaitKind::Dialog => 2,
        };
        if let Some(w) = waits.iter().filter(|w| w.connection == id).min_by_key(|w| rank(w.kind)) {
            return Some(Lead::Waits { kind: w.kind, agent: w.agent.clone().unwrap_or_else(|| "An agent".to_string()) });
        }
        let registry = ConnectionRegistry::global(cx).read(cx);
        let now = std::time::Instant::now();
        let opened = |k: SessionKey| registry.txn(k).map(|x| now.saturating_duration_since(x.opened_at));
        // The agent's own (its BEGIN, its write under its Autocommit off):
        // not yours, whatever terminal it is in.
        let agents = self.agent_own_txns(id, cx);
        let theirs: Vec<SessionKey> = agents.iter().filter_map(|(_, key, _)| *key).collect();
        let yours: Vec<SessionKey> = connection::sessions_with_transaction(id, cx).into_iter().filter(|k| !theirs.contains(k)).collect();
        if !yours.is_empty() {
            // The oldest one's time (board ST5).
            let key = yours.iter().copied().max_by_key(|k| opened(*k));
            let writes = key.and_then(|k| registry.txn(k)).and_then(|x| {
                if x.uncounted() {
                    Some(jnana_terminal::prompt::writes_text(0, true))
                } else {
                    let n = x.writes.to_vec().len();
                    (n > 0).then(|| jnana_terminal::prompt::writes_text(n, false))
                }
            });
            return Some(Lead::Yours { key, open: key.and_then(opened), writes });
        }
        agents.into_iter().next().map(|(tab, key, agent)| Lead::AgentTxn { tab, agent, open: key.and_then(opened) })
    }

    /// The agent's own open transactions on `id` (board LN6): its
    /// terminal, that terminal's session, and the agent by its shown name.
    pub(super) fn agent_own_txns(&self, id: Uuid, cx: &App) -> Vec<(EntityId, Option<SessionKey>, String)> {
        // QA Run 12 (defect 6): once released, a transaction the agent
        // began is the user's: no agent holds the connection and the
        // terminal has no agent any more.
        let held = crate::agents::hold_of(id, cx).is_some();
        self.terminals_of(id)
            .into_iter()
            .filter(|t| held || t.read(cx).agent().is_some())
            .filter_map(|t| {
                let tab = t.read(cx);
                let agent = tab.agent_own_txn()?;
                Some((t.entity_id(), tab.session_key(), crate::agents::shown_name(Some(id), &agent, cx)))
            })
            .collect()
    }

    /// The status bar's words for the agent's own open transaction on the
    /// front connection (board LN6): "Qa21Bot has a transaction open on
    /// Shop".
    pub(super) fn agent_txn_pill(&self, cx: &App) -> Option<String> {
        let id = self.front_connection()?;
        let (_, _, agent) = self.agent_own_txns(id, cx).into_iter().next()?;
        let conn = ConnectionRegistry::global(cx).read(cx).profile(id).map(|p| p.display_name()).unwrap_or_default();
        Some(format!("{agent} has a transaction open on {conn}"))
    }

    /// Board LN6: the terminal `tab` in front at its prompt, where its
    /// transaction shows.
    pub(super) fn show_terminal_txn(&mut self, tab: EntityId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(terminal) = self.terminal_tabs().into_iter().find(|t| t.entity_id() == tab) {
            self.select_terminal(&terminal, window, cx);
            terminal.update(cx, |t, cx| t.show_transaction(window, cx));
            cx.notify();
        }
    }

    /// Board LN4: the terminal whose Commit bar waits for the user, in
    /// front at its prompt; else the waiting step.
    pub(super) fn show_commit_waiter(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let waiting = self.terminals_of(id).into_iter().find(|t| {
            let t = t.read(cx);
            t.commit_waiter().is_some() || t.holds_write()
        });
        let Some(terminal) = waiting else {
            self.open_agent_waiting(id, window, cx);
            return;
        };
        self.select_terminal(&terminal, window, cx);
        terminal.update(cx, |t, cx| t.show_transaction(window, cx));
        cx.notify();
    }

    /// Whether `id` waits for the user: an agent's write or Commit, an
    /// agent-mode or allow-client question, or a Commit bar.
    fn needs_you(&self, id: Uuid, waits: &[crate::agents::wait_notify::Wait], cx: &App) -> bool {
        waits.iter().any(|w| w.connection == id) || !txn::pending_sessions(id, cx).is_empty()
    }

    /// The open connections other than the current one that wait for the
    /// user, in the bar's order (decision 6).
    pub fn others_needing_you(&self, cx: &App) -> Vec<Uuid> {
        let waits = self.agent_waits(cx);
        let current = self.conns.active_id();
        self.conns.tabs().iter().map(|t| t.id).filter(|id| Some(*id) != current && self.needs_you(*id, &waits, cx)).collect()
    }

    /// The switcher's Connected rows, in the bar's order.
    pub fn switcher_rows(&self, cx: &App) -> Vec<SwitcherRow> {
        let waits = self.agent_waits(cx);
        let registry = ConnectionRegistry::global(cx).read(cx);
        let current = self.conns.active_id();
        self.conns
            .tabs()
            .iter()
            .filter_map(|t| {
                let profile = registry.profile(t.id)?;
                let others = self.terminals_of(t.id).len() + self.schemas_of(t.id).len() + self.edits_of(t.id).len();
                Some(SwitcherRow {
                    id: t.id,
                    name: profile.display_name(),
                    environment: profile.environment.filter(|e| e.is_marked()).map(|e| environment_word(e, false)),
                    tabs: t.all().count() + others,
                    current: Some(t.id) == current,
                    needs_you: self.needs_you(t.id, &waits, cx),
                    open_txn: connection::has_open_transaction(t.id, cx),
                    running: t.all().any(|q| q.read(cx).is_running()) || self.terminals_of(t.id).iter().any(|x| x.read(cx).is_running()),
                    number: self.connection_number(t.id),
                    agent: crate::agents::hold_of(t.id, cx).map(|h| crate::agents::shown_name(Some(t.id), &h.agent, cx)),
                    down: down_word(&self.connection_state(t.id, cx)),
                })
            })
            .collect()
    }

    /// Makes `id` the current connection: the bar swaps to its tabs and
    /// its last front tab comes back. Nothing is cancelled.
    pub fn switch_connection(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        self.close_switcher(cx);
        self.select_connection(id, window, cx);
    }

    /// Whether the switcher is open (headless tests).
    pub fn switcher_open(&self) -> bool {
        self.switcher.is_some()
    }

    /// Opens the switcher under the header's ▾, showing the panel first
    /// when it is hidden.
    pub(super) fn open_switcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.switcher.is_some() {
            return;
        }
        if !self.show_sidebar {
            self.set_sidebar_visible(true, cx);
        }
        let ws = cx.entity().downgrade();
        let rows = self.switcher_rows(cx);
        let recent = self.recent_connections(cx);
        let current = self.conns.active_id();
        // Board CS: the ▾ menu says the state in full when line 2 adds the
        // front terminal's or a lost session (or shortens it).
        let state_full: Option<String> = current.and_then(|id| {
            let profile = ConnectionRegistry::global(cx).read(cx).profile(id).cloned()?;
            let line = self.switcher_state_line(id, &profile, cx);
            line.extra.is_some().then_some(line.full)
        });
        // Searching finds any saved connection, open or not.
        let saved: Vec<(Uuid, String, jnana_db::EngineMark)> = ProfileStore::global(cx)
            .read(cx)
            .profiles()
            .iter()
            .filter(|p| self.conns.get(p.id).is_none())
            .map(|p| (p.id, p.display_name(), p.mark()))
            .collect();
        let focus = self.focus_handle.clone();
        // The Connected rows as last shown, and the search field: the
        // rows refill while the switcher is open when their live marks or
        // tab counts change (decision 7).
        let shown = Rc::new(RefCell::new(rows));
        let field: Rc<RefCell<Option<Entity<InputState>>>> = Rc::new(RefCell::new(None));
        let fill: super::menu_search::Fill = {
            let (shown, field) = (shown.clone(), field.clone());
            Rc::new(move |menu, search, query, _, cx| {
                *field.borrow_mut() = Some(search.clone());
                let rows = shown.borrow().clone();
                switcher_menu(menu, search, query, ws.clone(), rows, recent.clone(), saved.clone(), current, state_full.clone(), cx)
            })
        };
        let first_fill = fill.clone();
        let menu = PopupMenu::build(window, cx, move |menu, window, cx| {
            let rem = window.rem_size();
            let menu = menu.action_context(focus).min_w(rem * 22.).max_h(rem * 32.).scrollable(true);
            // Board BH f1: "Switch connection…" on top.
            super::menu_search::searchable(menu, "Switch connection\u{2026}".into(), first_fill, window, cx)
        });
        let watched = menu.downgrade();
        self.switcher_refresh = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_millis(SWITCHER_REFRESH_MS)).await;
                let Some(menu) = watched.upgrade() else { break };
                let alive = this.update_in(cx, |this, window, cx| {
                    let rows = this.switcher_rows(cx);
                    if rows == *shown.borrow() {
                        return;
                    }
                    *shown.borrow_mut() = rows;
                    let search = field.borrow().clone();
                    if let Some(search) = search {
                        super::menu_search::refill(&menu, &search, fill.clone(), window, cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        }));
        let subscription = cx.subscribe_in(&menu, window, |this, _, _: &DismissEvent, window, cx| {
            this.switcher = None;
            this.switcher_refresh = None;
            // Esc (or a click outside) closed it without a pick: focus goes
            // back to the ▾ that opened it, not to the editor, so a stray
            // Tab or Enter doesn't type there. A pick closes it first and
            // puts the picked connection's tab in front.
            if this.show_sidebar {
                this.switcher_trigger.focus(window, cx);
            } else {
                this.focus_front(window, cx);
            }
            cx.notify();
        });
        menu.focus_handle(cx).focus(window, cx);
        self.switcher = Some((menu, subscription));
        cx.notify();
    }

    pub(super) fn close_switcher(&mut self, cx: &mut Context<Self>) {
        self.switcher_refresh = None;
        if self.switcher.take().is_some() {
            cx.notify();
        }
    }

    /// Saved connections that aren't open, last used first.
    fn recent_connections(&self, cx: &App) -> Vec<(Uuid, String, jnana_db::EngineMark)> {
        let mut saved: Vec<_> = ProfileStore::global(cx)
            .read(cx)
            .profiles()
            .iter()
            .filter(|p| self.conns.get(p.id).is_none() && p.last_used.is_some())
            .map(|p| (p.last_used, p.id, p.display_name(), p.mark()))
            .collect();
        saved.sort_by(|a, b| b.0.cmp(&a.0));
        saved.into_iter().take(RECENT).map(|(_, id, name, mark)| (id, name, mark)).collect()
    }

    /// The connection header (decision 5), above every panel's view.
    pub(super) fn render_connection_header(&self, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let current = self.conns.active_id();
        let registry = ConnectionRegistry::global(cx).read(cx);
        let profile = current.and_then(|id| registry.profile(id)).cloned();
        let ws = cx.entity().downgrade();
        // A narrow panel (decision 16) shortens words, never hides them.
        let narrow = narrow_panel(cx);

        // Line 1: the switcher's trigger.
        let title = match &profile {
            Some(p) => {
                let env = p.environment.filter(|e| e.is_marked());
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1p5()
                    .child(div().id("connection-header-name").test_support().aria_label(SharedString::from(p.display_name())).min_w_0().truncate().text_size(rems(13. / 15.)).font_weight(FontWeight::SEMIBOLD).text_color(theme.foreground).child(p.display_name()))
                    .children(env.map(|e| {
                        let color = if e == Environment::Production { theme.danger } else { theme.warning };
                        div().id("connection-header-env").test_support().aria_label(e.label()).flex_none().text_xs().font_weight(FontWeight::MEDIUM).text_color(color).child(environment_word(e, narrow))
                    }))
            }
            None => h_flex()
                .flex_1()
                .min_w_0()
                .gap_1p5()
                .child(div().id("connection-header-name").test_support().aria_label("No connection").text_size(rems(13. / 15.)).font_weight(FontWeight::SEMIBOLD).text_color(theme.foreground).child("No connection")),
        };
        // Beside both lines: the engine mark, twice a row's, in its colour. A
        // press on it opens the switcher, as one on the name does.
        let (icon, engine) = match &profile {
            Some(p) => (jnana_ui::engine_icon(p.mark(), cx), jnana_ui::engine_mark_label(p.mark())),
            None => (Icon::new(AppIcon::Connections).text_color(theme.muted_foreground), "No connection"),
        };
        let mark = div()
            .id("connection-header-mark")
            .test_support()
            .role(gpui_kit::Role::Image)
            .aria_label(engine)
            .flex_none()
            .pl(rems(0.5))
            // Room for the focus ring of the button beside it.
            .pr(rems(0.2))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, window, cx| this.open_switcher(window, cx)))
            .child(icon.size(jnana_ui::TWO_LINE_MARK));
        let trigger = Button::new("connection-switcher")
            .track_focus(&self.switcher_trigger)
            .ghost()
            .small()
            .w_full()
            .accessibility_label("Switch connection")
            // The popover opens on a mouse press; a keyboard or
            // accessibility press (Enter, Space, AXPress) arrives as a
            // keyboard click, which the popover doesn't see (build 9).
            .on_click({
                let ws = ws.clone();
                move |event, window, cx| {
                    if event.is_keyboard() {
                        _ = ws.update(cx, |ws, cx| ws.open_switcher(window, cx));
                    }
                }
            })
            // The ▾ in the right-edge column, where line 2's state dot stands.
            .child(h_flex().w_full().min_w_0().gap_1p5().child(title).child(MarkColumn::new(Icon::new(IconName::ChevronDown).xsmall().text_color(theme.muted_foreground))));
        let menu = self.switcher.as_ref().map(|(m, _)| m.clone());
        let open = menu.is_some();
        let switcher = Popover::new("connection-switcher-popover")
            .appearance(false)
            .overlay_closable(false)
            .open(open)
            .on_open_change({
                let ws = ws.clone();
                move |open, window, cx| {
                    _ = ws.update(cx, |ws, cx| if *open { ws.open_switcher(window, cx) } else { ws.close_switcher(cx) });
                }
            })
            .trigger(trigger)
            .trigger_style(gpui_kit::StyleRefinement::default().w_full())
            .content(move |_, _, _| menu.clone().map(|m| m.into_any_element()).unwrap_or_else(|| div().into_any_element()));

        let line2 = match (current, &profile) {
            (Some(id), Some(p)) => self.render_header_status(id, p, ws, cx),
            _ => {
                // First run (board BH f9): the header asks for a connection.
                let add = if cfg!(target_os = "macos") { "\u{2318}N" } else { "Ctrl+N" };
                // Build 12: the long line was cut in a normal panel; the
                // short one shows, the long one is its label.
                let text: SharedString = format!("Pick a connection, or add one ({add})").into();
                let label: SharedString = format!("Pick a connection, or add one ({add}). The + opens the same picker.").into();
                div()
                    .id("connection-header-status")
                    .test_support()
                    .aria_label(label)
                    // A narrow panel wraps it, never cuts it.
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(text)
                    .into_any_element()
            }
        };
        // Line 2: the words under the name, and the state dot in the
        // right-edge column, under the ▾. The connected state is
        // the green dot alone; it has no word.
        let dot = match (current, &profile) {
            (Some(id), Some(p)) => {
                let word = self.switcher_state_line(id, p, cx).word;
                let label = SharedString::from(word.label());
                Some(MarkColumn::new(div().id("connection-header-dot").test_support().role(gpui_kit::Role::Label).aria_label(label).child(word.mark())))
            }
            _ => None,
        };
        // The header as one group that names all it shows: the connection,
        // its URL and its state (the dot has no word of its own).
        let group_label: SharedString = match (current, &profile) {
            (Some(id), Some(p)) => format!("{}, {}, {}", p.display_name(), connection_url(p), self.switcher_state_line(id, p, cx).word.label()).into(),
            _ => "Connection header".into(),
        };
        let lines = v_flex().flex_1().min_w_0().gap(rems(0.125)).child(switcher).child(
            h_flex()
                .w_full()
                .min_w_0()
                .items_center()
                .gap_1p5()
                .px(rems(0.5))
                .child(div().flex_1().min_w_0().child(line2))
                .children(dot),
        );
        h_flex()
            .id("connection-header")
            .test_support()
            .role(gpui_kit::Role::Group)
            .aria_label(group_label)
            .flex_none()
            .w_full()
            // As high as two lines of a tab, so that the lines under both meet.
            .min_h(jnana_ui::BAR_HEIGHT * 2.)
            .items_center()
            .px(rems(0.5))
            // Three lines of words (an open transaction) fit in it too.
            .pt(rems(0.3125))
            .pb(rems(0.375))
            .border_b_1()
            .border_color(theme.border)
            .bg(theme.sidebar)
            .child(mark)
            .child(lines)
            .into_any_element()
    }

    /// Line 2: the one thing to know about the current connection, then
    /// "1 other needs you".
    fn render_header_status(&self, id: Uuid, profile: &jnana_db::ConnectionProfile, ws: WeakEntity<Self>, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let waits = self.agent_waits(cx);
        let others = self.others_needing_you(cx);
        let narrow = narrow_panel(cx);
        let words = |text: String, color: Hsla| div().min_w_0().truncate().text_color(color).child(text);
        let row = || h_flex().min_w_0().gap(rems(0.375)).items_center();
        // Phase 21b (Plan item 3): while the Agent panel shows right below,
        // line 2 leaves the agent and Release… to it (its title and ⋯).
        let agent_panel_open = self.is_sidebar_visible()
            && self.shown_sidebar_view(cx) == super::SidebarView::Agent
            && super::agent_ui::agent_page_here(id, cx);
        let hold = crate::agents::hold_of(id, cx).filter(|_| !agent_panel_open);
        let mut first: AnyElement = div().into_any_element();
        // Board LN: a wait leads the line, then your transaction, then the
        // agent's own; each names who and what, so no agent follows them
        // and none offers Release (Waiting > Running > Uncommitted, ST).
        let lead = self.line2_lead(id, &waits, cx);
        // Beside "1 other", a named wait drops the agent's name (LN7).
        let short = !others.is_empty();
        let violet = jnana_ui::Tone::Agent.fg(cx);
        let name_el = |name: String| div().flex_none().font_weight(FontWeight::SEMIBOLD).text_color(violet).child(name);
        let bot = |id: &'static str, agent: &str| AgentMark::new(id, agent.to_string()).small();
        let mut busy = true;
        // What leads the line is never cut.
        let mut whole = false;
        // The state offers buttons: what stands at the right end goes under
        // them, so it never covers one.
        let mut buttoned = false;
        // Two of them, already on a line of their own.
        let mut stacked_buttons = false;
        // A named wait or the agent's transaction on the left: the right
        // end says just "1 other" (LN7).
        let named = matches!(lead, Some(Lead::Waits { .. } | Lead::AgentTxn { .. }));
        // A tunnel that says nothing: a transaction on the line doesn't hide
        // it. Said beside it where there's room, and always in its tooltip.
        let silent = ConnectionRegistry::global(cx).read(cx).tunnel_silent(id);
        let said_silent = |aria: String| if silent { format!("{aria} \u{00B7} {}", ConnState::NotAnswering.words()) } else { aria };
        match lead {
            Some(Lead::Waits { kind, agent }) => {
                let (name, text, aria) = wait_words(kind, &agent, narrow, short);
                let ws = ws.clone();
                let activate: Activate = Rc::new(move |window, cx| {
                    _ = ws.update(cx, |ws, cx| match kind {
                        // LN4: the terminal with the Commit bar.
                        WaitKind::Commit => ws.show_commit_waiter(id, window, cx),
                        // LN3: the waiting step, its card in front.
                        _ => ws.open_agent_waiting(id, window, cx),
                    });
                });
                // A kit text button: focusable, Enter and Space as a click.
                let button = Button::new("connection-header-waiting")
                    .text()
                    .xsmall()
                    .min_w_0()
                    .gap(rems(0.25))
                    .accessibility_label(SharedString::from(aria))
                    .child(div().pr(rems(0.125)).child(StateMark::new(MarkKind::Waiting).tight()))
                    // Narrow: "Waiting", then the bare bot (LN3, LN4).
                    .when(narrow, |b| b.child(words(text.clone(), theme.warning)).child(div().pl(rems(0.25)).child(bot("connection-header-wait-mark", &agent))))
                    .when(!narrow, |b| b.child(bot("connection-header-wait-mark", &agent)).children(name.map(name_el)).child(words(text.clone(), theme.warning)));
                first = keyboard_button(button, activate).min_w_0().into_any_element();
            }
            Some(Lead::Yours { key, open, writes }) => {
                let (text, aria) = own_txn_words(open, writes.as_deref(), narrow);
                let aria = said_silent(aria);
                let ws = ws.clone();
                // LN2, LN5: your terminal at its prompt (or the query tab's
                // Commit bar), as the status bar's "Transaction open" does.
                let activate: Activate = Rc::new(move |window, cx| {
                    _ = ws.update(cx, |ws, cx| match key {
                        Some(key) => ws.open_commit_bar(key, window, cx),
                        None => ws.focus_front(window, cx),
                    });
                });
                // The time and what was written stay whole (decision 16):
                // where one line can't hold both, what was written goes
                // under the time. Never under the state's dot.
                let (kept, rest) = match text.find(" · ") {
                    Some(at) => (text[..at].to_string(), Some(text[at + 1..].to_string())),
                    None => (text, None),
                };
                let part = |id: &'static str, text: String| div().id(id).test_support().flex_none().whitespace_nowrap().child(text);
                let button = Button::new("connection-header-txn")
                    .text()
                    .xsmall()
                    .min_w_0()
                    .max_w_full()
                    .h_auto()
                    .gap(rems(0.375))
                    .tooltip(SharedString::from(aria.clone()))
                    .accessibility_label(SharedString::from(aria))
                    .child(StateMark::new(MarkKind::Uncommitted).tight())
                    .child(
                        h_flex()
                            .min_w_0()
                            .flex_wrap()
                            .gap_x_1()
                            .text_color(theme.warning)
                            .child(part("connection-header-txn-time", kept))
                            .children(rest.map(|rest| part("connection-header-txn-writes", rest)))
                            .children((silent && !narrow).then(|| part("connection-header-txn-silent", format!("\u{00B7} {}", ConnState::NotAnswering.words())))),
                    );
                whole = true;
                first = keyboard_button(button, activate).min_w_0().into_any_element();
            }
            Some(Lead::AgentTxn { tab, agent, open }) => {
                let (name, text, aria) = agent_txn_words(&agent, open, narrow);
                let aria = said_silent(aria);
                let text = if silent && !narrow { format!("{text} \u{00B7} {}", ConnState::NotAnswering.words()) } else { text };
                let ws = ws.clone();
                // LN6: the agent's terminal, where the transaction is.
                let activate: Activate = Rc::new(move |window, cx| {
                    _ = ws.update(cx, |ws, cx| ws.show_terminal_txn(tab, window, cx));
                });
                let button = Button::new("connection-header-agent-txn")
                    .text()
                    .xsmall()
                    .min_w_0()
                    .gap(rems(0.25))
                    .tooltip(SharedString::from(aria.clone()))
                    .accessibility_label(SharedString::from(aria))
                    .child(div().pr(rems(0.125)).child(StateMark::new(MarkKind::Uncommitted).tight()))
                    .child(bot("connection-header-txn-mark", &agent))
                    // The agent's name gives way before the time.
                    .when_some(name, |b, name| b.child(div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).text_color(violet).child(name)).child(div().px(rems(0.125)).text_color(theme.muted_foreground).child("\u{00B7}")))
                    .child(div().flex_none().whitespace_nowrap().text_color(theme.warning).child(text));
                first = keyboard_button(button, activate).min_w_0().into_any_element();
            }
            None => busy = false,
        }
        // A question of its SSH tunnel leads the line, over all else (boards
        // `ssh-new-server`, `ssh-server-asks`, `ssh-program`).
        let ssh = jnana_connections::SshAsks::try_global(cx).and_then(|asks| {
            let asks = asks.read(cx);
            asks.of_profile(id).map(|w| (w.clone(), asks.held(w.id)))
        });
        if let Some((waiting, held)) = ssh {
            let said = SharedString::from(if held { format!("Not shown while you type: {}", waiting.words()) } else { waiting.words() });
            let question = waiting.id;
            busy = true;
            let asks = row()
                .w_full()
                .id("connection-header-ssh")
                .test_support()
                .role(gpui_kit::Role::Label)
                .aria_label(said.clone())
                .child(div().flex_1().min_w_0().truncate().text_color(theme.warning).child(said.clone()))
                .child(
                    Button::new("connection-header-answer")
                        .outline()
                        .xsmall()
                        .label(jnana_connections::ssh_button_words(&waiting))
                        .on_click(move |_, window, cx| jnana_connections::answer_ssh_wait(question, window, cx)),
                );
            first = told_while(&said, said.clone(), asks).w_full().into_any_element();
        }
        if !busy {
            // Board CS: the connection's own state in ConnWord's words,
            // mark and actions; the terminal in front, or a lost session
            // of another tab, said in place.
            // Never "Connected" in words: the dot at the right edge says it,
            // and the line gives the URL (user, host, port, database).
            let line = self.switcher_state_line(id, profile, cx);
            let is_url = line.word == ConnWord::Connected && (line.text == "Connected" || line.text == profile.target());
            let text = if is_url { connection_url(profile) } else { line.text.clone() };
            // The label carries what the line shows: the URL while connected
            // (the dot beside it says the state), else the state's full words.
            let spoken: SharedString = if is_url { text.clone().into() } else { line.full.clone().into() };
            let color = match &line.word {
                ConnWord::Connected => theme.muted_foreground,
                w => w.color(cx),
            };
            let extra = line.extra.clone().map(|extra| -> AnyElement {
                let dot = div().flex_none().text_color(theme.muted_foreground).child("\u{00B7}");
                match extra {
                    Extra::ThisTerminal { word, text, full } => h_flex()
                        .id("connection-header-this-terminal")
                        .test_support()
                        .aria_label(SharedString::from(full))
                        .min_w_0()
                        .gap(rems(0.375))
                        .child(dot)
                        .child(div().min_w_0().truncate().font_weight(FontWeight::MEDIUM).text_color(word.color(cx)).child(text))
                        .into_any_element(),
                    Extra::Lost { text, .. } => {
                        // CS15: a click fronts the tab whose session was lost.
                        let ws = ws.clone();
                        let activate: Activate = Rc::new(move |window, cx| {
                            _ = ws.update(cx, |ws, cx| ws.show_lost_session(id, window, cx));
                        });
                        let button = Button::new("connection-header-lost")
                            .text()
                            .xsmall()
                            .min_w_0()
                            .accessibility_label(SharedString::from(text.clone()))
                            .child(div().flex_none().whitespace_nowrap().font_weight(FontWeight::MEDIUM).text_color(theme.warning).child(text));
                        h_flex().min_w_0().gap(rems(0.375)).child(dot).child(keyboard_button(button, activate)).into_any_element()
                    }
                }
            });
            let buttons: Vec<AnyElement> = self
                .without_box_retry(id, line.actions.clone(), cx)
                .iter()
                .enumerate()
                .map(|(i, (action, target))| {
                    let ws = ws.clone();
                    let (action, target) = (*action, *target);
                    let button_id = if i == 0 { SharedString::from("connection-header-connect") } else { SharedString::from(format!("connection-header-action-{i}")) };
                    Button::new(button_id)
                        .outline()
                        .xsmall()
                        .label(action.label())
                        .on_click(move |_, window, cx| {
                            _ = ws.update(cx, |ws, cx| ws.run_conn_action(id, action, target, window, cx));
                        })
                        .into_any_element()
                })
                .collect();
            // While it connects, the one thing to do is give up: where Try
            // again stands otherwise, and drawn as it is.
            let cancel = ConnectionRegistry::global(cx).read(cx).is_connecting(id).then(|| {
                let ws = ws.clone();
                Button::new("connection-header-cancel").outline().xsmall().label("Cancel").on_click(move |_, _, cx| {
                    _ = ws.update(cx, |ws, cx| ws.cancel_connecting(id, cx));
                })
            });
            // Two buttons beside the words would push them out: they stand
            // on a line of their own.
            let stacked = buttons.len() + usize::from(cancel.is_some()) > 1;
            buttoned = !buttons.is_empty() || cancel.is_some();
            stacked_buttons = stacked;
            let content = if stacked {
                v_flex()
                    .w_full()
                    .min_w_0()
                    .items_start()
                    .gap(rems(0.25))
                    .child(row().max_w_full().child(words(text, color)).children(extra))
                    .child(h_flex().w_full().flex_wrap().gap(rems(0.375)).children(buttons).children(cancel))
            } else {
                row().child(words(text, color)).children(extra).children(buttons).children(cancel)
            };
            let content = content
                .w_full()
                .id("connection-header-state")
                .test_support()
                .role(gpui_kit::Role::Label)
                .aria_label(spoken.clone())
                .aria_value(spoken);
            // The state's mark is the dot at the header's right edge.
            let full = SharedString::from(line.full.clone());
            first = told_while(&full, full.clone(), content).w_full().into_any_element();
        }
        // Board ST6: "Connected · [bot] QaBot", Release… on the right. The
        // name drops when narrow, beside others waiting and beside a button:
        // the mark stands alone, the name in its tooltip (a name cut to a
        // letter reads as none). Narrow, with others waiting or a button,
        // the agent gives way altogether. Board LN: never after a wait or a
        // transaction, whose words already say who (none on yours).
        let beside_button = buttoned && !stacked_buttons;
        let bare = narrow || !others.is_empty() || beside_button;
        let agent = hold.filter(|_| !busy && !(narrow && (!others.is_empty() || beside_button))).map(|hold| crate::agents::shown_name(Some(id), &hold.agent, cx));
        let release = agent.as_ref().filter(|_| !busy && !narrow && others.is_empty() && !beside_button).map(|_| {
            let ws = ws.clone();
            Button::new("connection-header-release")
                .ghost()
                .xsmall()
                .label("Release…")
                .on_click(move |_, window, cx| {
                    _ = ws.update(cx, |ws, cx| ws.request_release(id, window, cx));
                })
        });
        let agent_part = agent.map(|agent| {
            let label = SharedString::from(format!("{agent} holds this connection, open Agent"));
            // A press opens the Agent page, where Release… is, whether
            // Release… stands here or gave way to a button.
            let ws = ws.clone();
            let activate: Activate = Rc::new(move |window, cx| {
                _ = ws.update(cx, |ws, cx| ws.open_agent_activity(window, cx));
            });
            let button = Button::new("connection-header-agent")
                .text()
                .xsmall()
                .min_w_0()
                .max_w_full()
                .gap(rems(0.25))
                .tooltip(label.clone())
                .accessibility_label(label)
                .child(AgentMark::new("connection-header-agent-mark", agent.clone()).small())
                .when(!bare, |b| b.child(div().id("connection-header-agent-name").test_support().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).text_color(violet).child(agent)));
            h_flex()
                // Alone, the mark is never cut. With its name, short of room
                // the name is cut with "…", never drawn over what stands
                // beside it: the words before it give way first.
                .map(|d| if bare { d.flex_none() } else { d.min_w(rems(4.5)).overflow_hidden() })
                .items_center()
                .gap(rems(0.25))
                .pl(if busy || beside_button || !others.is_empty() { rems(0.375) } else { rems(0.) })
                // The dot goes where it would only take the mark's room.
                .when(!busy && !buttoned && others.is_empty(),|d| d.child(div().px(rems(0.25)).text_color(theme.muted_foreground).child("\u{00B7}")))
                .child(keyboard_button(button, activate).min_w_0())
        });
        let others_button = others.first().copied().map(|to| {
            let ws = ws.clone();
            // Beside a named wait or the agent's transaction, "1 other" at
            // every width, so the left keeps its words (LN7).
            let text = others_words(others.len(), narrow || named);
            // A kit text button: focusable, Enter and Space as a click.
            let activate: Activate = Rc::new(move |window, cx| {
                _ = ws.update(cx, |ws, cx| ws.switch_connection(to, window, cx));
            });
            let button = Button::new("connection-header-others")
                .text()
                .xsmall()
                // Its full words for assistive technology, narrow or not.
                .accessibility_label(SharedString::from(others_words(others.len(), false)))
                .gap(rems(0.25))
                .child(StateMark::new(MarkKind::Waiting).tight())
                .child(div().text_color(theme.warning).child(text));
            keyboard_button(button, activate).flex_none()
        });
        // An agent alone shares the line with one button: the box stays two
        // lines high.
        if buttoned && (others_button.is_some() || (stacked_buttons && agent_part.is_some())) {
            let under = h_flex().w_full().min_w_0().gap_2().justify_between().child(div().min_w_0().children(agent_part)).children(release).children(others_button);
            return v_flex().w_full().min_w_0().gap(rems(0.25)).text_xs().child(first).child(under).into_any_element();
        }
        h_flex()
            .w_full()
            .min_w_0()
            .gap_2()
            .justify_between()
            .text_xs()
            // Beside your transaction, what stands after it goes to the next
            // line before its words are broken.
            .when(whole, |d| d.flex_wrap())
            // The left gives way; "1 other needs you" beside it stays whole.
            .child(h_flex().min_w_0().overflow_hidden().map(|d| if whole { d.flex_auto() } else { d.flex_1() }).items_center().child(div().min_w_0().overflow_hidden().child(first)).children(agent_part).id("connection-header-left").test_support())
            .children(release)
            .children(others_button)
            .into_any_element()
    }
}

/// `child` with the tooltip `tip`, for as long as it is in the state `key`:
/// the box is named by it, so a change of state takes an open tooltip away
/// rather than leave the old words over the new ones.
pub(super) fn told_while<C: IntoElement>(key: &str, tip: SharedString, child: C) -> impl IntoElement + gpui_kit::Styled + use<C> {
    div()
        .id(SharedString::from(format!("tip-{key}")))
        .test_support()
        .flex()
        .min_w_0()
        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
        .child(child)
}

/// The URL line 2 gives while connected: `user@host:port/database`.
fn connection_url(profile: &jnana_db::ConnectionProfile) -> String {
    if profile.user.is_empty() { profile.target() } else { format!("{}@{}", profile.user, profile.target()) }
}

type Activate = Rc<dyn Fn(&mut Window, &mut App)>;

/// A header action: a click, and Enter or Space while it has focus, run
/// `activate`. Taken on key down, as the switcher's trigger is, so a key
/// press alone acts (GPUI's own keyboard click waits for the key up) and
/// never twice (the key down is stopped before the button sees it).
fn keyboard_button(button: Button, activate: Activate) -> gpui_kit::Div {
    let on_key = activate.clone();
    div()
        .capture_key_down(move |e: &gpui_kit::KeyDownEvent, window, cx| {
            let k = &e.keystroke;
            if (k.key == "enter" || k.key == "space") && !k.modifiers.modified() {
                window.prevent_default();
                cx.stop_propagation();
                if !e.is_held {
                    on_key(window, cx);
                }
            }
        })
        .child(button.on_click(move |_, window, cx| activate(window, cx)))
}

/// The switcher (board BH1): Connected, Recent, All connections… and New
/// connection…, then the current connection's commands.
#[allow(clippy::too_many_arguments)]
fn switcher_menu(
    menu: PopupMenu,
    search: &Entity<InputState>,
    query: &str,
    ws: WeakEntity<Workspace>,
    rows: Vec<SwitcherRow>,
    recent: Vec<(Uuid, String, jnana_db::EngineMark)>,
    saved: Vec<(Uuid, String, jnana_db::EngineMark)>,
    current: Option<Uuid>,
    state_full: Option<String>,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    use super::menu_search::matches;
    let dark = cx.theme().is_dark();
    let mut menu = menu.item(super::menu_search::search_field(search));
    let searching = !query.is_empty();
    let rows: Vec<SwitcherRow> = rows.into_iter().filter(|r| matches(&r.name, query)).collect();
    // Searching: every saved connection that matches, not only the recent.
    let recent: Vec<_> = if searching { saved.into_iter().filter(|(_, name, _)| matches(name, query)).collect() } else { recent };
    if searching && rows.is_empty() && recent.is_empty() {
        return menu.item(PopupMenuItem::new(format!("No connection matches \u{201C}{query}\u{201D}")).disabled(true));
    }
    // QA Run 12: a connection that failed or was never connected is no
    // "Connected" row: those sit under "Not connected", with their word.
    let (up, down): (Vec<SwitcherRow>, Vec<SwitcherRow>) = rows.into_iter().partition(|r| r.down.is_none());
    let had_up = !up.is_empty();
    let mut rows: Vec<(Option<&'static str>, SwitcherRow)> = Vec::new();
    for (i, row) in up.into_iter().enumerate() {
        rows.push(((i == 0).then_some("Connected"), row));
    }
    for (i, row) in down.into_iter().enumerate() {
        rows.push(((i == 0).then_some("Not connected"), row));
    }
    for (label, row) in rows {
        if let Some(label) = label {
            if label == "Not connected" && had_up {
                menu = menu.separator();
            }
            menu = menu.label(label);
        }
        let id = row.id;
        let ws = ws.clone();
        let mark = ConnectionRegistry::global(cx).read(cx).profile(id).map(|p| p.mark());
        let shown = row.clone();
        let closer = ws.clone();
        menu = menu.item(
            PopupMenuItem::element(move |_, cx| {
                let closer = closer.clone();
                let theme = cx.theme();
                let row = &shown;
                let tabs = if row.tabs == 1 { "1 tab".to_string() } else { format!("{} tabs", row.tabs) };
                let mut label = format!("{}, {tabs}", row.name);
                if let Some(agent) = &row.agent {
                    label.push_str(&format!(", {agent} holds it"));
                }
                if row.needs_you {
                    label.push_str(", waiting for you");
                }
                if let Some(word) = &row.down {
                    label.push_str(&format!(", {}", word.label()));
                }
                h_flex()
                    .id(SharedString::from(format!("switcher-row-{}", row.id)))
                    .test_support()
                    .aria_label(SharedString::from(label))
                    .w_full()
                    .min_w_0()
                    .gap(rems(0.5))
                    .children(mark.map(|m| jnana_ui::engine_mark(m).size(rems(0.875)).flex_none().text_color(jnana_ui::engine_color(m, dark))))
                    .child(div().min_w_0().truncate().when(row.current, |d| d.font_weight(FontWeight::SEMIBOLD)).child(row.name.clone()))
                    .children(row.environment.map(|e| {
                        let color = if e == "Production" { theme.danger } else { theme.warning };
                        div().flex_none().text_xs().text_color(color).child(e)
                    }))
                    // Not connected: its state, in the shared words and colour.
                    .children(row.down.as_ref().map(|w| div().flex_none().text_xs().text_color(w.color(cx)).child(w.label())))
                    .child(div().flex_1())
                    // An agent holds it: the bare violet bot (board EP).
                    .when(row.agent.is_some(), |d| {
                        d.child(Icon::new(AppIcon::Agent).size(jnana_ui::TAB_ICON).flex_none().text_color(jnana_ui::Tone::Agent.fg(cx)))
                    })
                    .when(row.needs_you, |d| d.child(StateMark::new(MarkKind::Waiting).tight()))
                    .when(!row.needs_you && row.open_txn, |d| d.child(StateMark::new(MarkKind::Uncommitted).tight()))
                    .when(!row.needs_you && !row.open_txn && row.running, |d| d.child(StateMark::new(MarkKind::Running).tight()))
                    .child(div().flex_none().text_xs().text_color(theme.muted_foreground).child(tabs))
                    // Its ⌃⌘N, as faint text like the kit's menu hints.
                    .children(row.number.map(|n| div().flex_none().text_xs().text_color(theme.muted_foreground).child(connection_key_hint(n))))
                    // Its ✕, last: the row's own click never sees it.
                    .child(IconButton::row_end(format!("switcher-close-{}", row.id), AppIcon::Close, format!("Close {}", row.name)).on_click(
                        move |_, window, cx| {
                            cx.stop_propagation();
                            _ = closer.update(cx, |ws, cx| {
                                ws.close_switcher(cx);
                                ws.request_close_connection(id, window, cx);
                            });
                        },
                    ))
            })
            .checked(row.current)
            .on_click(move |_, window, cx| {
                _ = ws.update(cx, |ws, cx| ws.switch_connection(id, window, cx));
            }),
        );
    }
    if !recent.is_empty() {
        menu = menu.separator().label(if searching { "Saved" } else { "Recent" });
        for (id, name, mark) in recent {
            let ws = ws.clone();
            menu = menu.item(PopupMenuItem::new(name).icon(jnana_ui::engine_mark(mark)).on_click(move |_, window, cx| {
                _ = ws.update(cx, |ws, cx| {
                    ws.close_switcher(cx);
                    ws.pressed_to_open(id, cx);
                    ws.open_connection(id, window, cx);
                });
            }));
        }
    }
    // Searching shows the matches only.
    if searching {
        return menu;
    }
    let all = ws.clone();
    let new = ws.clone();
    menu = menu
        .separator()
        .item(PopupMenuItem::new("All connections…").action(Box::new(ShowConnectionsView)).on_click(move |_, window, cx| {
            _ = all.update(cx, |ws, cx| ws.close_switcher(cx));
            window.dispatch_action(Box::new(ShowConnectionsView), cx);
        }))
        .item(PopupMenuItem::new("New connection…").action(Box::new(NewConnection)).on_click(move |_, window, cx| {
            _ = new.update(cx, |ws, cx| {
                ws.close_switcher(cx);
                ws.run_command(ShellCommand::NewConnection, window, cx);
            });
        }));
    match current {
        Some(id) => current_connection_items(menu.separator(), id, &ws, state_full, cx),
        None => menu,
    }
}

/// Board CS: the connection state, told the same everywhere.
impl Workspace {
    /// The terminal in front on `id`, when one is: its own session's word.
    pub(super) fn front_terminal_word(&self, id: Uuid, cx: &App) -> Option<(Entity<jnana_terminal::TerminalTab>, ConnWord)> {
        let t = self.front_terminal().filter(|t| t.read(cx).connection() == id && self.conns.active_id() == Some(id))?;
        // CS6: a lost session says since when ("Session lost · 1 min ago").
        let word = match t.read(cx).conn_word(cx) {
            ConnWord::SessionLost { ago: None } => ConnWord::SessionLost { ago: t.read(cx).lost_since().map(|at| jnana_ui::status::ago(at.elapsed())) },
            w => w,
        };
        Some((t, word))
    }

    /// The query or table tab in front on `id`, while its session is lost.
    pub(super) fn front_lost_tab(&self, id: Uuid, cx: &App) -> Option<Entity<jnana_query::QueryTab>> {
        if self.conns.active_id() != Some(id) || self.front_terminal().is_some() {
            return None;
        }
        self.front_query().filter(|t| t.read(cx).connection(cx) == Some(id) && t.read(cx).session_is_lost())
    }

    /// The switcher header's line 2 for `id` (its state part).
    pub(super) fn switcher_state_line(&self, id: Uuid, profile: &jnana_db::ConnectionProfile, cx: &App) -> SwitcherLine {
        let state = self.connection_state(id, cx);
        let registry = ConnectionRegistry::global(cx).read(cx);
        let name = profile.display_name();
        let target = profile.target();
        let short = jnana_ui::PaneLayout::global(cx).sidebar_width().is_some_and(|w| w < gpui_kit::px(SHORT_PANEL));
        let terminal = self.front_terminal_word(id, cx).map(|(_, w)| w);
        // The connection may well be connected while the tab in front has
        // lost its session: the line says that of the tab.
        let lost_tab = self.front_lost_tab(id, cx).filter(|_| terminal.is_none());
        let query_tab = lost_tab.is_some();
        let tab_failed = lost_tab.is_some_and(|t| t.read(cx).reconnect_failed());
        let mut line = switcher_line(&Facts {
            state: &state,
            name: &name,
            host: &profile.host,
            target: &target,
            terminal: terminal.or_else(|| query_tab.then_some(ConnWord::SessionLost { ago: None })),
            query_tab,
            tab_failed,
            lost: registry.lost_sessions(id).len(),
            waits_for_click: self.waits_for_click(id, cx),
            apply_pending: self.apply_pending.contains(&id),
            short,
        });
        line.actions = super::conn_line::after_a_stop(line.actions, self.open_stopped(id, cx));
        line
    }

    /// Run 12e: an open on `id` the user stopped (Esc) stands: an attempt
    /// was made, so its button is Retry, never Connect (board CS).
    pub(super) fn open_stopped(&self, id: Uuid, cx: &App) -> bool {
        // A Cancel leaves Connect, not Try again.
        self.terminals_of(id).iter().any(|t| {
            let t = t.read(cx);
            t.stopped_by_user() && !t.cancelled_by_user()
        })
    }

    /// `actions` without Try again while the box over the tabs offers it for
    /// `id` (it is not drawn under the first page).
    pub(super) fn without_box_retry(&self, id: Uuid, mut actions: Vec<(ConnAction, Target)>, cx: &App) -> Vec<(ConnAction, Target)> {
        if self.start_page.is_none() && jnana_connections::connect_box_up(id, cx) {
            actions.retain(|(action, _)| *action != ConnAction::Retry);
        }
        actions
    }

    /// The header's Cancel beside "Connecting to …": the connect is dropped,
    /// the connection is idle, and a terminal waiting for it says so. No
    /// error anywhere, and nothing connects by itself after it.
    pub(super) fn cancel_connecting(&mut self, id: Uuid, cx: &mut Context<Self>) {
        let cancelled = ConnectionRegistry::global(cx).update(cx, |r, cx| r.stop_connect(id, cx));
        if !cancelled {
            return;
        }
        for terminal in self.terminals_of(id) {
            terminal.update(cx, |t, cx| t.connect_cancelled(cx));
        }
        cx.notify();
    }

    /// CS15: an action of the switcher or the status bar. On the
    /// connection: Connect (asking for a password first when none is
    /// kept), Retry, Reconnect (only its lost sessions), Enter password…;
    /// on the terminal in front: its own session again.
    pub(super) fn run_conn_action(&mut self, id: Uuid, action: ConnAction, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        match (target, action) {
            // The terminal's own action, as its prompt margin runs it.
            (Target::Terminal, action) => {
                if let Some((tab, _)) = self.front_terminal_word(id, cx) {
                    tab.update(cx, |t, cx| t.run_conn_action(action, window, cx));
                }
            }
            (Target::Tab, _) => {
                if let Some(tab) = self.front_lost_tab(id, cx) {
                    tab.update(cx, |t, cx| t.reconnect_session(window, cx));
                }
            }
            (Target::Connection, ConnAction::EnterPassword) => {
                let ws = cx.entity().downgrade();
                jnana_connections::password_prompt::ask_password(id, window, cx, move |_, cx| {
                    _ = ws.update(cx, |ws, cx| ws.reconnect_now(id, cx));
                });
            }
            (Target::Connection, ConnAction::Connect) => {
                // Restored at launch without a kept password (phase 21):
                // ask for it first, then connect.
                if jnana_connections::password_prompt::needs_password(id, cx) {
                    let ws = cx.entity().downgrade();
                    jnana_connections::password_prompt::ask_password(id, window, cx, move |_, cx| {
                        _ = ws.update(cx, |ws, cx| ws.reconnect_now(id, cx));
                    });
                    return;
                }
                self.reconnect_now(id, cx);
            }
            (Target::Connection, ConnAction::Reconnect | ConnAction::Retry) => self.request_reconnect(id, window, cx),
        }
        cx.notify();
    }

    /// CS row 3: the title of a tab of `id` whose session was lost, other
    /// than the one in front ("Query 2").
    pub(super) fn lost_tab_title(&self, id: Uuid, cx: &App) -> Option<String> {
        let lost = ConnectionRegistry::global(cx).read(cx).lost_sessions(id);
        if lost.is_empty() {
            return None;
        }
        let front_terminal = self.front_terminal().map(|t| t.entity_id());
        let front_query = self.front_query().map(|q| q.entity_id());
        if let Some(t) = self.terminals.iter().map(|(_, t)| t).find(|t| Some(t.entity_id()) != front_terminal && t.read(cx).session_key().is_some_and(|k| lost.contains(&k))) {
            return Some(t.read(cx).title().to_string());
        }
        let c = self.conns.get(id)?;
        let q = c.all().find(|q| Some(q.entity_id()) != front_query && q.read(cx).session_key(cx).is_some_and(|k| lost.contains(&k)))?;
        Some(q.read(cx).title().to_string())
    }

    /// CS15: "1 session lost" fronts the tab whose session was lost.
    pub(super) fn show_lost_session(&mut self, id: Uuid, window: &mut Window, cx: &mut Context<Self>) {
        let lost = ConnectionRegistry::global(cx).read(cx).lost_sessions(id);
        if let Some(terminal) = self.terminals.iter().map(|(_, t)| t.clone()).find(|t| t.read(cx).session_key().is_some_and(|k| lost.contains(&k))) {
            self.select_terminal(&terminal, window, cx);
            return;
        }
        let tab = self.conns.get(id).and_then(|c| c.all().find(|q| q.read(cx).session_key(cx).is_some_and(|k| lost.contains(&k))).cloned());
        if let Some(tab) = tab
            && self.conns.show_query(&tab)
        {
            self.focus_front(window, cx);
            cx.notify();
        }
    }
}

/// The current connection's commands (what its tab's menu had; EP board:
/// Close connection is last and apart).
fn current_connection_items(menu: PopupMenu, id: Uuid, workspace: &WeakEntity<Workspace>, state_full: Option<String>, cx: &App) -> PopupMenu {
    // Board CS: the ▾ menu says the state in full when the line shortens
    // or adds the front terminal's or a lost session.
    let menu = match state_full {
        Some(full) => menu.item(PopupMenuItem::new(full).disabled(true)).separator(),
        None => menu,
    };
    let registry = ConnectionRegistry::global(cx).read(cx);
    let name = registry.profile(id).map(|p| p.display_name()).unwrap_or_default();
    let status = registry.status(id);
    // Reconnect works from any state: it replaces a live session too.
    let can_reconnect = status != ConnStatus::Connecting;
    let can_end_session = status == ConnStatus::Connected;
    let ws = |w: &WeakEntity<Workspace>| w.clone();
    let (edit, terminal, reconnect, session, close) = (ws(workspace), ws(workspace), ws(workspace), ws(workspace), ws(workspace));
    menu.item(PopupMenuItem::new("New terminal here").action(Box::new(jnana_terminal::OpenTerminal)).on_click(move |_, window, cx| {
        _ = terminal.update(cx, |ws, cx| {
            ws.close_switcher(cx);
            ws.pressed_to_open(id, cx);
            ws.open_terminal(Some(id), window, cx);
        });
    }))
    .item(PopupMenuItem::new(format!("Edit {name}…")).on_click(move |_, window, cx| {
        _ = edit.update(cx, |ws, cx| ws.close_switcher(cx));
        crate::dialogs::edit_connection(id, crate::dialogs::EditSection::Connection, window, cx)
    }))
    .item({
        let ws = workspace.clone();
        PopupMenuItem::new("Duplicate connection…").on_click(move |_, window, cx| {
            _ = ws.update(cx, |ws, cx| ws.close_switcher(cx));
            crate::dialogs::duplicate_connection(id, window, cx)
        })
    })
    .when(can_reconnect, |menu| {
        menu.item(PopupMenuItem::new("Reconnect").on_click(move |_, window, cx| {
            _ = reconnect.update(cx, |ws, cx| {
                ws.close_switcher(cx);
                ws.request_reconnect(id, window, cx);
            });
        }))
    })
    // The session ends; the tabs stay (the old tab menu's Disconnect).
    .when(can_end_session, |menu| {
        menu.item(PopupMenuItem::new("End session, keep tabs").on_click(move |_, window, cx| {
            _ = session.update(cx, |ws, cx| {
                ws.close_switcher(cx);
                ws.request_disconnect(id, window, cx);
            });
        }))
    })
    // Last and apart: the tabs close and are remembered.
    .separator()
    .item(PopupMenuItem::new("Close connection").on_click(move |_, window, cx| {
        _ = close.update(cx, |ws, cx| {
            ws.close_switcher(cx);
            ws.request_close_connection(id, window, cx);
        });
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// QA Run 12: a failed or never-connected connection isn't listed as
    /// "Connected" in the switcher; it says its state.
    #[test]
    fn a_failed_connection_is_not_a_connected_row() {
        use jnana_ui::status::ConnState;
        assert_eq!(down_word(&ConnState::Connected), None);
        assert_eq!(down_word(&ConnState::Connecting), None);
        assert_eq!(down_word(&ConnState::Lost), None, "the connection is up; a session lost is said on its line");
        assert_eq!(down_word(&ConnState::Idle).map(|w| w.label()), Some("Not connected"));
        assert!(down_word(&ConnState::Failed("Connection refused".into())).is_some());
    }

    /// Board LN3, LN4, LN7: who waits, and for what; narrow keeps
    /// "Waiting" (the bot follows); beside "1 other" the name drops.
    #[test]
    fn a_wait_names_who_and_what() {
        let words = |k, n, s| wait_words(k, "Qa21Bot", n, s);
        assert_eq!(words(WaitKind::Ok, false, false), (Some("Qa21Bot".into()), "waits for your OK".into(), "Qa21Bot waits for your OK".into()));
        assert_eq!(words(WaitKind::Commit, false, false), (Some("Qa21Bot".into()), "waits for your Commit".into(), "Qa21Bot waits for your Commit".into()));
        assert_eq!(words(WaitKind::Ok, true, false), (None, "Waiting".into(), "Qa21Bot waits for your OK".into()));
        assert_eq!(words(WaitKind::Commit, true, true), (None, "Waiting".into(), "Qa21Bot waits for your Commit".into()));
        assert_eq!(words(WaitKind::Commit, false, true), (None, "Waits for your Commit".into(), "Qa21Bot waits for your Commit".into()));
    }

    /// Board LN2, LN5: your transaction, no agent, no pause mark.
    #[test]
    fn your_transaction_says_how_long_and_its_writes() {
        let t = Some(Duration::from_secs(134));
        assert_eq!(own_txn_words(t, Some("1 write"), false), ("Transaction open 2:14 · 1 write".into(), "Transaction open 2:14 · 1 write".into()));
        assert_eq!(own_txn_words(t, Some("1 write"), true), ("Txn open 2:14".into(), "Transaction open 2:14 · 1 write".into()));
        assert_eq!(own_txn_words(t, None, false).0, "Transaction open 2:14");
        assert_eq!(own_txn_words(None, None, true).0, "Txn open");
    }

    /// Board LN6: the agent's own transaction.
    #[test]
    fn the_agents_transaction_names_it() {
        let t = Some(Duration::from_secs(12));
        assert_eq!(agent_txn_words("Qa21Bot", t, false), (Some("Qa21Bot".into()), "Transaction open 0:12".into(), "Qa21Bot · Transaction open 0:12".into()));
        assert_eq!(agent_txn_words("Qa21Bot", t, true), (None, "Txn 0:12".into(), "Qa21Bot · Transaction open 0:12".into()));
    }

    /// Board LN7: "1 other" beside a named wait, at every width.
    #[test]
    fn beside_a_named_wait_the_others_shorten() {
        assert_eq!(others_words(1, false), "1 other needs you");
        assert_eq!(others_words(1, true), "1 other");
    }
}
