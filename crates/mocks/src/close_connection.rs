//! Board `close-connection`: a way to close any open connection, the last one
//! included. A ✕ on each row under "Open" and on the switcher's connected
//! rows, "Close connection" in the menus, the question and the window with no
//! connection open.
//!
//! Closing a connection always remembers its tabs: they come back when it is
//! opened again (only closing a tab forgets it). So nothing is asked unless
//! something is lost or stops: it closes at once, and the status bar offers
//! Reopen.
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. The ✕ is quiet ink until the pointer or the keyboard
//!   reaches it; danger stays on the question's button.
//! - Type: the rows' and menus' own.
//! - Layout: the ✕ is the last thing on a row, in a column of its own, which
//!   every other row keeps empty so the state dots stay in line.
//! - One idea: an open connection is closed from the end of its row, in one
//!   click, and Reopen takes it back.
//!
//! Order is by importance:
//! - the question goes from what can't be got back (changes that roll back,
//!   changes that haven't run, edits to a file) to what merely stops (the
//!   running query, the agent's hold); its first line carries the most weight;
//! - the panel lists open connections first, the one in front first; a row
//!   reads name, environment (Production before anything else beside the
//!   name), state, then the ✕, quiet;
//! - a menu has what is used most first and "Close connection" last, apart.
//!
//! Where another guideline breaks that order:
//! - "All connections" keeps the list's own order, not the open ones first:
//!   a row never moves when it is opened or closed, and "Open" above already
//!   puts the open ones on top;
//! - "Delete…" costs more than closing but is not last: the menu's last,
//!   separate place belongs to "Close connection", and "End session, keep
//!   tabs" therefore stands above it.
//!
//! The rows are `ListRow`s; the app's Connections panel already draws its rows
//! with it. The switcher's rows are its own element in a kit popup: the app
//! would put the same `IconButton` in them. The question is the app's kit
//! dialog with `DialogWords`, drawn here flat.
//!
//! Not here: the components (`jnana_ui::system`), the live panel
//! (`jnana_explorer`), the switcher and the question (the app's `header_ui`
//! and `disconnect_ui`).

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window, div, rems};
use jnana_db::{EngineMark, Environment};
use jnana_ui::system::{
    AgentMark, BottomLine, Caption, DialogWords, EmptyState, IconButton, ListRow, MarkColumn, MarkKind, MenuRow, Reach, SectionHeader, StateMark, StatusDot, Tone, divider,
};
use jnana_ui::{AppIcon, engine_icon, environment_color};

use crate::{Board, EntryPoint};

pub const CLOSE_CONNECTION: Board = Board {
    id: "close-connection",
    phase: "33",
    title: "Close any connection",
    note: "Every open connection has a ✕, the only one too. It closes at once, with Reopen in the status bar; it asks only where something would be lost or stop.",
    entry_points: &[
        EntryPoint { place: "✕ on a row under Open in the Connections panel", opens: "closes that connection (asks only if something would be lost or stop)", new: true },
        EntryPoint { place: "✕ on a connected row of the switcher (▾)", opens: "the same, without switching to it first", new: true },
        EntryPoint { place: "the panel row's right-click menu, \"Close connection\"", opens: "the same; in place of today's \"Disconnect\", which kept the tabs", new: true },
        EntryPoint { place: "the panel row's right-click menu, \"End session, keep tabs\"", opens: "ends the session only", new: true },
        EntryPoint { place: "the ▾ menu's last line, \"Close connection\"", opens: "closes the current connection; was \"Disconnect…\"", new: false },
        EntryPoint { place: "⌘K, \"Close connection\"", opens: "closes the current connection", new: false },
        EntryPoint { place: "⌘K, a connection row's actions, \"Close connection\"", opens: "closes that connection; was \"Disconnect\"", new: false },
        EntryPoint { place: "macOS menu bar, File, \"Close Connection\"", opens: "closes the current connection", new: false },
        EntryPoint { place: "\"Reopen\" beside the status bar's note", opens: "the connection just closed, as it was", new: true },
        EntryPoint { place: "shortcut: none", opens: "⌘W closes a tab; ⇧⌘W and Ctrl+Shift+W close the window", new: false },
    ],
    size: (1440., 1800.),
    root: "close-connection",
    render,
};

/// An open connection's row under "Open": its tabs and whether its session is
/// live.
#[derive(Clone, Copy)]
struct Open {
    tabs: &'static str,
    live: bool,
}

const SHOP: Open = Open { tabs: "4 tabs", live: true };
const WAREHOUSE: Open = Open { tabs: "2 tabs", live: true };

/// What one connection's row shows after its name.
#[derive(Clone, Copy)]
enum State {
    Closed,
    /// Under "All connections" while open: its dot, no ✕.
    Listed,
    /// Under "Open", with the ✕ as a board draws it.
    Open(Open, Option<Reach>),
}

fn env_tag(env: Environment, cx: &App) -> AnyElement {
    div().min_w_0().truncate().text_xs().text_color(environment_color(env, cx.theme())).child(env.label()).into_any_element()
}

fn quiet(text: &'static str, cx: &App) -> AnyElement {
    div().flex_none().text_xs().text_color(cx.theme().muted_foreground).child(text).into_any_element()
}

/// The ✕ of an open connection, named for it.
fn close(id: &str, name: &str, reach: Option<Reach>) -> IconButton {
    let button = IconButton::row_end(format!("{id}-close"), AppIcon::Close, format!("Close {name}"));
    match reach {
        Some(reach) => button.reached_by(reach),
        None => button,
    }
}

/// The ✕'s column at a row's very end: 24 px, empty where nothing closes.
fn end(content: Option<IconButton>) -> AnyElement {
    div().flex_none().w(rems(24. / 15.)).children(content).into_any_element()
}

/// The dot's column: the green dot of a live session, else empty.
fn dot(id: &str, live: bool) -> MarkColumn {
    if live {
        MarkColumn::new(StatusDot::new(Tone::Success).label("Connected").id(SharedString::from(format!("{id}-live"))))
    } else {
        MarkColumn::new(div())
    }
}

/// One connection's row in the panel: name, environment, state, ✕.
fn row(id: &'static str, mark: EngineMark, name: &'static str, env: Option<Environment>, state: State, cx: &App) -> AnyElement {
    let mut line = ListRow::new(id, name).leading(MarkColumn::new(engine_icon(mark, cx).small()));
    if let Some(env) = env {
        line = line.after_title(env_tag(env, cx));
    }
    let (live, button) = match state {
        State::Closed => (false, None),
        State::Listed => (true, None),
        State::Open(open, reach) => {
            line = line.trailing(quiet(open.tabs, cx));
            (open.live, Some(close(id, name, reach)))
        }
    };
    line.trailing(dot(id, live)).trailing(end(button)).into_any_element()
}

/// The connection header over every panel: the current connection and its
/// address, or that there is none.
fn header(id: &'static str, open: bool, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let chevron = || MarkColumn::new(Icon::new(AppIcon::Expanded).xsmall().text_color(theme.muted_foreground));
    let (first, second) = if open {
        (
            ListRow::new(format!("{id}-name"), "Shop")
                .leading(MarkColumn::new(engine_icon(EngineMark::Postgres, cx).small()))
                .after_title(env_tag(Environment::Production, cx))
                .trailing(chevron()),
            Some(ListRow::new(format!("{id}-url"), "app@db.shop:5432/shop").tone(Tone::Muted).leading(MarkColumn::new(div())).trailing(dot(id, true))),
        )
    } else {
        (
            ListRow::new(format!("{id}-name"), "No connection")
                .tone(Tone::Muted)
                .leading(MarkColumn::new(Icon::new(AppIcon::Connections).small().text_color(theme.muted_foreground)))
                .trailing(chevron()),
            None,
        )
    };
    v_flex().w_full().p_1().border_b_1().border_color(theme.border).child(first).children(second).into_any_element()
}

/// The Connections panel: the header, the panel's bar, the open rows (if
/// any) and the whole list.
fn panel(id: &'static str, open: Vec<AnyElement>, open_meta: &'static str, all: Vec<AnyElement>, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let ids: [&'static str; 3] = match id {
        "cc-two" => ["cc-two-bar", "cc-two-open", "cc-two-all"],
        "cc-one" => ["cc-one-bar", "cc-one-open", "cc-one-all"],
        _ => ["cc-none-bar", "cc-none-open", "cc-none-all"],
    };
    let bar = ListRow::new(ids[0], "Connections")
        .heading()
        .trailing(IconButton::in_bar_end(format!("{id}-filter"), AppIcon::Filter, "Filter"))
        .trailing(IconButton::in_bar_end(format!("{id}-new"), AppIcon::Add, "New connection"))
        .trailing(IconButton::in_bar_end(format!("{id}-group"), AppIcon::NewGroup, "New group"))
        .trailing(IconButton::in_bar_end(format!("{id}-look"), AppIcon::Refresh, "Look for databases"));
    let has_open = !open.is_empty();
    v_flex()
        .id(id)
        .w_full()
        .bg(theme.sidebar)
        .border_1()
        .border_color(theme.border)
        .child(header(id, has_open, cx))
        .child(div().w_full().px_1().border_b_1().border_color(theme.border).child(bar))
        .child(
            v_flex()
                .w_full()
                .p_1()
                .gap_px()
                .children(has_open.then(|| SectionHeader::new(ids[1], "Open").meta(open_meta)))
                .children(open)
                .child(SectionHeader::new(ids[2], "All connections").meta("6"))
                .children(all),
        )
        .into_any_element()
}

/// Every saved connection, in the list's own order. `shop` and `warehouse`:
/// whether each is open.
fn all(ids: [&'static str; 6], shop: State, warehouse: State, cx: &App) -> Vec<AnyElement> {
    let [analytics, archive, ledger, reporting, shop_id, warehouse_id] = ids;
    vec![
        row(analytics, EngineMark::MySql, "analytics", None, State::Closed, cx),
        row(archive, EngineMark::MariaDb, "archive 2024", None, State::Closed, cx),
        row(ledger, EngineMark::Oracle, "ledger", Some(Environment::Staging), State::Closed, cx),
        row(reporting, EngineMark::Postgres, "reporting", Some(Environment::Production), State::Closed, cx),
        row(shop_id, EngineMark::Postgres, "Shop", Some(Environment::Production), shop, cx),
        row(warehouse_id, EngineMark::MariaDb, "Warehouse", None, warehouse, cx),
    ]
}

fn two_open(cx: &App) -> AnyElement {
    let open = vec![
        row("cc-two-shop", EngineMark::Postgres, "Shop", Some(Environment::Production), State::Open(SHOP, None), cx),
        row("cc-two-wh", EngineMark::MariaDb, "Warehouse", None, State::Open(WAREHOUSE, None), cx),
    ];
    let ids = ["cc-two-a", "cc-two-h", "cc-two-l", "cc-two-r", "cc-two-shop-all", "cc-two-wh-all"];
    panel("cc-two", open, "6 tabs", all(ids, State::Listed, State::Listed, cx), cx)
}

fn one_open(cx: &App) -> AnyElement {
    let open = vec![row("cc-one-shop", EngineMark::Postgres, "Shop", Some(Environment::Production), State::Open(SHOP, None), cx)];
    let ids = ["cc-one-a", "cc-one-h", "cc-one-l", "cc-one-r", "cc-one-shop-all", "cc-one-wh"];
    panel("cc-one", open, "4 tabs", all(ids, State::Listed, State::Closed, cx), cx)
}

/// The ✕ in each of its states, on a row of its own.
fn button_states(cx: &App) -> AnyElement {
    let shop = |id: &'static str, open: Open, reach: Option<Reach>| {
        row(id, EngineMark::Postgres, "Shop", Some(Environment::Production), State::Open(open, reach), cx)
    };
    let ended = Open { tabs: "4 tabs", live: false };
    v_flex()
        .w_full()
        .gap_px()
        .child(Caption::new("cc-st-rest-c", "At rest"))
        .child(shop("cc-st-rest", SHOP, None))
        .child(Caption::new("cc-st-over-c", "Under the pointer"))
        .child(shop("cc-st-over", SHOP, Some(Reach::Pointer)))
        .child(Caption::new("cc-st-keys-c", "With the keyboard"))
        .child(shop("cc-st-keys", SHOP, Some(Reach::Keyboard)))
        .child(Caption::new("cc-st-end-c", "Session ended, still open"))
        .child(shop("cc-st-end", ended, None))
        .into_any_element()
}

/// A menu's surface, as the kit draws a popup.
fn menu(id: &'static str, rows: Vec<AnyElement>, cx: &App) -> AnyElement {
    let theme = cx.theme();
    v_flex()
        .id(id)
        .w_full()
        .p_1()
        .gap_px()
        .bg(theme.popover)
        .text_color(theme.popover_foreground)
        .border_1()
        .border_color(theme.border)
        .rounded(theme.radius)
        .children(rows)
        .into_any_element()
}

fn item(id: &'static str, label: &'static str) -> AnyElement {
    MenuRow::new(id, label).into_any_element()
}

fn line() -> AnyElement {
    div().w_full().py_0p5().child(divider("")).into_any_element()
}

/// A connected row of the switcher: name, environment, tabs, key, ✕.
#[allow(clippy::too_many_arguments)]
fn switch_row(id: &'static str, mark: EngineMark, name: &'static str, env: Option<Environment>, tabs: &'static str, key: &'static str, reach: Option<Reach>, cx: &App) -> AnyElement {
    let mut row = ListRow::new(id, name).leading(MarkColumn::new(engine_icon(mark, cx).small()));
    if let Some(env) = env {
        row = row.after_title(env_tag(env, cx));
    }
    row.selected(reach.is_some())
        .quiet_selection()
        .trailing(quiet(tabs, cx))
        .trailing(quiet(key, cx))
        .trailing(end(Some(close(id, name, reach))))
        .into_any_element()
}

fn switcher(cx: &App) -> AnyElement {
    let theme = cx.theme();
    let search = div()
        .w_full()
        .px_2()
        .py_1()
        .border_b_1()
        .border_color(theme.border)
        .child(Caption::new("cc-sw-search", "Switch connection…"))
        .into_any_element();
    let recent = |id: &'static str, mark: EngineMark, name: &'static str| {
        ListRow::new(id, name).leading(MarkColumn::new(engine_icon(mark, cx).small())).into_any_element()
    };
    menu(
        "cc-switcher",
        vec![
            search,
            SectionHeader::new("cc-sw-connected", "Connected").into_any_element(),
            switch_row("cc-sw-shop", EngineMark::Postgres, "Shop", Some(Environment::Production), "4 tabs", "⌃⌘1", None, cx),
            switch_row("cc-sw-wh", EngineMark::MariaDb, "Warehouse", None, "2 tabs", "⌃⌘2", Some(Reach::Pointer), cx),
            line(),
            SectionHeader::new("cc-sw-recent", "Recent").into_any_element(),
            recent("cc-sw-rep", EngineMark::Postgres, "reporting"),
            recent("cc-sw-led", EngineMark::Oracle, "ledger"),
            line(),
            item("cc-sw-all", "All connections…"),
            item("cc-sw-new", "New connection…"),
            line(),
            item("cc-sw-term", "New terminal here"),
            item("cc-sw-edit", "Edit Shop…"),
            item("cc-sw-dup", "Duplicate connection…"),
            item("cc-sw-re", "Reconnect"),
            item("cc-sw-end", "End session, keep tabs"),
            line(),
            item("cc-sw-close", "Close connection"),
        ],
        cx,
    )
}

/// The panel row's right-click menu on an open connection. `ids` are its own;
/// `live`: its session is still up, so it can be ended.
fn row_menu(id: &'static str, ids: [&'static str; 11], live: bool, cx: &App) -> AnyElement {
    let [switch, query, term, edit, rename, dup, group, check, copy, end_session, close_item] = ids;
    let mut rows = vec![
        item(switch, "Switch to its tab"),
        item(query, "New query tab in it"),
        item(term, "New terminal in it"),
        line(),
        item(edit, "Edit connection…"),
        item(rename, "Rename"),
        item(dup, "Duplicate…"),
        item(copy, "Copy connection string"),
        MenuRow::new(group, "Move to group").hint("▸").into_any_element(),
        item(check, "Check again"),
        line(),
    ];
    if live {
        rows.push(item(end_session, "End session, keep tabs"));
    }
    rows.push(MenuRow::new(SharedString::from(format!("{id}-delete")), "Delete…").danger().into_any_element());
    rows.push(line());
    rows.push(item(close_item, "Close connection"));
    menu(id, rows, cx)
}

/// One stake of the question: its mark, what happens, and "Show" where there
/// is a tab to show. The first line carries the most weight.
fn stake(id: &'static str, mark: AnyElement, words: &'static str, show: bool, first: bool, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let button = show.then(|| {
        Button::new(SharedString::from(format!("{id}-show"))).ghost().xsmall().text_color(theme.muted_foreground).label("Show")
    });
    h_flex()
        .w_full()
        .h(rems(24. / 15.))
        .gap_2()
        .items_center()
        .child(MarkColumn::new(mark))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(if first { theme.popover_foreground } else { theme.muted_foreground })
                .font_weight(if first { FontWeight::MEDIUM } else { FontWeight::NORMAL })
                .child(DialogWords::new(id, words)),
        )
        .children(button)
        .into_any_element()
}

/// The question, in the dialog's parts.
fn question(cx: &App) -> AnyElement {
    let theme = cx.theme();
    let state = |kind: MarkKind| StateMark::new(kind).tight().into_any_element();
    v_flex()
        .id("cc-question")
        .w(rems(29.3333))
        .p_4()
        .gap_3()
        .bg(theme.popover)
        .border_1()
        .border_color(theme.border)
        .rounded(theme.radius_lg)
        .child(div().text_color(theme.popover_foreground).font_weight(FontWeight::SEMIBOLD).child(DialogWords::new("cc-q-title", "Close Shop?")))
        .child(
            v_flex()
                .gap_1()
                .text_sm()
                .child(stake("cc-q-txn", state(MarkKind::Uncommitted), "2 changes roll back", true, true, cx))
                .child(stake("cc-q-edits", state(MarkKind::NotRun), "1 change that hasn\u{2019}t run is discarded", true, false, cx))
                .child(stake("cc-q-disk", state(MarkKind::Failed), "Your edits to report.sql are lost", true, false, cx))
                .child(stake("cc-q-running", state(MarkKind::Running), "The running query stops", true, false, cx))
                .child(stake(
                    "cc-q-agent",
                    AgentMark::new("cc-q-agent-mark", "RaviBot").small().into_any_element(),
                    "RaviBot loses the connection",
                    false,
                    false,
                    cx,
                )),
        )
        .child(
            h_flex()
                .w_full()
                .justify_end()
                .gap_2()
                .child(Button::new("cc-q-cancel").outline().label("Cancel"))
                .child(Button::new("cc-q-go").danger().label("Close connection")),
        )
        .into_any_element()
}

/// The status bar's right end after a close: the note and Reopen.
fn status(id: &'static str, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let note = h_flex()
        .gap_2()
        .items_center()
        .child(Caption::new(format!("{id}-note"), "Closed Shop"))
        .child(Button::new(SharedString::from(format!("{id}-reopen"))).ghost().xsmall().text_color(theme.link).label("Reopen"));
    div()
        .id(id)
        .w_full()
        .border_1()
        .border_color(theme.border)
        .child(BottomLine::new().end(Some(note.into_any_element())))
        .into_any_element()
}

fn nothing_at_stake(cx: &App) -> AnyElement {
    v_flex()
        .w_full()
        .gap_1()
        .child(Caption::new("cc-ns-c", "Closes at once; the status bar says"))
        .child(status("cc-ns", cx))
        .into_any_element()
}

/// The window after the last connection closed.
fn empty_window(cx: &App) -> AnyElement {
    let theme = cx.theme();
    let rail = v_flex()
        .flex_none()
        .p_1()
        .gap_1()
        .bg(theme.sidebar)
        .border_r_1()
        .border_color(theme.border)
        .child(IconButton::in_rail("cc-rail-conn", AppIcon::Connections, "Connections").pressed(true))
        .child(IconButton::in_rail("cc-rail-db", AppIcon::Schema, "Database"))
        .child(IconButton::in_rail("cc-rail-scripts", AppIcon::Query, "Scripts"))
        .child(IconButton::in_rail("cc-rail-agent", AppIcon::Agent, "Agent"));
    let ids = ["cc-none-a", "cc-none-h", "cc-none-l", "cc-none-r", "cc-none-shop", "cc-none-wh"];
    let rows = all(ids, State::Closed, State::Closed, cx);
    let main = v_flex().flex_1().min_w_0().h(rems(24.)).items_center().justify_center().child(
        EmptyState::new("cc-empty", AppIcon::Connections, "No connection open").action("cc-empty-new", "New connection…", |_, _, _| {}),
    );
    v_flex()
        .id("cc-window")
        .w_full()
        .border_1()
        .border_color(theme.border)
        .child(
            h_flex()
                .w_full()
                .items_start()
                .child(rail)
                .child(div().flex_none().w(rems(22.)).child(panel("cc-none", Vec::new(), "", rows, cx)))
                .child(main),
        )
        .child(status("cc-none-status", cx))
        .into_any_element()
}

/// One headed part of the board.
fn part(id: &'static str, title: &'static str, body: AnyElement) -> AnyElement {
    v_flex().flex_1().min_w_0().gap_1().child(SectionHeader::new(id, title).large()).child(body).into_any_element()
}

fn render(_: &mut Window, cx: &mut App) -> AnyElement {
    let cx: &App = cx;
    let panels = h_flex()
        .w_full()
        .items_start()
        .gap(rems(1.6))
        .child(part("cc-h-two", "Two open", v_flex().w_full().gap_3().child(two_open(cx)).child(button_states(cx)).into_any_element()))
        .child(part("cc-h-one", "One open", one_open(cx)))
        .child(part("cc-h-switcher", "Switcher", switcher(cx)));
    let live_menu = row_menu(
        "cc-rm",
        ["cc-rm-switch", "cc-rm-query", "cc-rm-term", "cc-rm-edit", "cc-rm-rename", "cc-rm-dup", "cc-rm-group", "cc-rm-check", "cc-rm-copy", "cc-rm-end", "cc-rm-close"],
        true,
        cx,
    );
    let ended_menu = row_menu(
        "cc-re",
        ["cc-re-switch", "cc-re-query", "cc-re-term", "cc-re-edit", "cc-re-rename", "cc-re-dup", "cc-re-group", "cc-re-check", "cc-re-copy", "cc-re-end", "cc-re-close"],
        false,
        cx,
    );
    let asked = h_flex()
        .w_full()
        .items_start()
        .gap(rems(1.6))
        .child(part(
            "cc-h-menu",
            "Row menu",
            h_flex()
                .w_full()
                .items_start()
                .gap_2()
                .child(v_flex().flex_1().min_w_0().gap_1().child(Caption::new("cc-rm-c", "Open")).child(live_menu))
                .child(v_flex().flex_1().min_w_0().gap_1().child(Caption::new("cc-re-c", "Session ended")).child(ended_menu))
                .into_any_element(),
        ))
        .child(part("cc-h-question", "Something at stake", question(cx)))
        .child(part("cc-h-none", "Nothing at stake", nothing_at_stake(cx)));
    v_flex()
        .id(CLOSE_CONNECTION.root)
        .w_full()
        .px(rems(1.))
        .py(rems(0.8))
        .gap(rems(1.2))
        .child(panels)
        .child(asked)
        .child(part("cc-h-last", "After closing the last one", empty_window(cx)))
        .test_support()
        .into_any_element()
}
