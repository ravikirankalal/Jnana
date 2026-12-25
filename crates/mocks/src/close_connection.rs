//! Board `close-connection`: a way to close any open connection, the last one
//! included. A ✕ on every open row of the Connections panel and the switcher,
//! the menus' words ("Close connection…"), the question and the window with
//! no connection open.
//!
//! Closing a connection always remembers its tabs: they come back when it is
//! opened again (only closing a tab forgets it). So the question names only
//! what really is lost or stops, and with nothing of that kind there is no
//! question, only a note.
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. The ✕ is muted ink; danger stays on the question's
//!   button.
//! - Type: the rows' and menus' own.
//! - Layout: the ✕ stands just before the state dot, so the right edge's
//!   column of dots does not move and closed rows are unchanged.
//! - One idea: an open row is the row with a ✕, drawn at rest. A ✕ that only
//!   a hover shows would not be found by the person who is looking for a way
//!   to close.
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
use gpui_kit::{AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window, div, rems};
use jnana_db::{EngineMark, Environment};
use jnana_ui::system::{BottomLine, Caption, DialogWords, IconButton, ListRow, MarkColumn, MenuRow, Reach, SectionHeader, StatusDot, Tone, divider};
use jnana_ui::{AppIcon, engine_icon, environment_color};

use crate::{Board, EntryPoint};

pub const CLOSE_CONNECTION: Board = Board {
    id: "close-connection",
    phase: "33",
    title: "Close any connection",
    note: "Every open connection has a ✕, the only one too. Its tabs come back when it is opened again; it asks only when something would be lost or stop.",
    entry_points: &[
        EntryPoint { place: "✕ on an open row of the Connections panel", opens: "closes that connection (asks if something would be lost or stop)", new: true },
        EntryPoint { place: "✕ on an open row of the switcher (▾)", opens: "the same, without switching to it first", new: true },
        EntryPoint { place: "the panel row's right-click menu, \"Close connection…\"", opens: "the same; in place of today's \"Disconnect\", which kept the tabs", new: true },
        EntryPoint { place: "the panel row's right-click menu, \"End session, keep tabs\"", opens: "ends the session only", new: true },
        EntryPoint { place: "the ▾ menu's last line, \"Close connection…\"", opens: "closes the current connection; was \"Disconnect…\"", new: false },
        EntryPoint { place: "⌘K, \"Close connection…\"", opens: "closes the current connection", new: false },
        EntryPoint { place: "⌘K, a connection row's actions, \"Close connection…\"", opens: "closes that connection; was \"Disconnect\"", new: false },
        EntryPoint { place: "macOS menu bar, File, \"Close Connection…\"", opens: "closes the current connection", new: false },
        EntryPoint { place: "shortcut: none", opens: "⌘W closes a tab; ⇧⌘W and Ctrl+Shift+W close the window", new: false },
    ],
    size: (1440., 1800.),
    root: "close-connection",
    render,
};

/// An open connection's row: its tabs (under "Open" only), whether its
/// session is live, whether it is the current one.
#[derive(Clone, Copy)]
struct Open {
    tabs: Option<&'static str>,
    live: bool,
    current: bool,
}

const SHOP: Open = Open { tabs: Some("4 tabs"), live: true, current: true };
const WAREHOUSE: Open = Open { tabs: Some("2 tabs"), live: true, current: false };
/// The same connection where "All connections" lists it again.
const LISTED: Open = Open { tabs: None, live: true, current: false };

fn env_tag(env: Environment, cx: &App) -> AnyElement {
    div().min_w_0().truncate().text_xs().text_color(environment_color(env, cx.theme())).child(env.label()).into_any_element()
}

fn quiet(text: &'static str, cx: &App) -> AnyElement {
    div().flex_none().text_xs().text_color(cx.theme().muted_foreground).child(text).into_any_element()
}

/// The ✕ of an open connection, named for it.
fn close(id: &str, name: &str, reach: Option<Reach>) -> IconButton {
    let button = IconButton::new(format!("{id}-close"), AppIcon::Close, format!("Close {name}")).tone(Tone::Muted);
    match reach {
        Some(reach) => button.reached_by(reach),
        None => button,
    }
}

/// The right edge's column: the green dot of a live session, else empty.
fn dot(id: &str, live: bool) -> MarkColumn {
    if live {
        MarkColumn::new(StatusDot::new(Tone::Success).label("Connected").id(SharedString::from(format!("{id}-live"))))
    } else {
        MarkColumn::new(div())
    }
}

/// One connection's row in the panel. `open` is `None` for a closed one.
fn row(id: &'static str, mark: EngineMark, name: &'static str, env: Option<Environment>, open: Option<Open>, reach: Option<Reach>, cx: &App) -> AnyElement {
    let mut line = ListRow::new(id, name).leading(MarkColumn::new(engine_icon(mark, cx).small()));
    if let Some(env) = env {
        line = line.after_title(env_tag(env, cx));
    }
    if let Some(open) = open {
        if open.current {
            line = line.trailing(div().flex_none().text_xs().text_color(cx.theme().link).child("this tab"));
        }
        if let Some(tabs) = open.tabs {
            line = line.trailing(quiet(tabs, cx));
        }
        line = line.trailing(close(id, name, reach));
    }
    line.trailing(dot(id, open.is_some_and(|o| o.live))).into_any_element()
}

/// The connection header over every panel: two lines, or first run's words
/// when none is open.
fn header(id: &'static str, open: bool, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let (first, second) = if open {
        (
            ListRow::new(format!("{id}-name"), "Shop")
                .leading(MarkColumn::new(engine_icon(EngineMark::Postgres, cx).small()))
                .after_title(env_tag(Environment::Production, cx))
                .trailing(MarkColumn::new(Icon::new(AppIcon::Expanded).xsmall().text_color(theme.muted_foreground))),
            ListRow::new(format!("{id}-url"), "app@db.shop:5432/shop").tone(Tone::Muted).leading(MarkColumn::new(div())).trailing(dot(id, true)),
        )
    } else {
        (
            ListRow::new(format!("{id}-name"), "No connection")
                .leading(MarkColumn::new(Icon::new(AppIcon::Connections).small().text_color(theme.muted_foreground)))
                .trailing(MarkColumn::new(Icon::new(AppIcon::Expanded).xsmall().text_color(theme.muted_foreground))),
            ListRow::new(format!("{id}-url"), "Pick a connection, or add one (⌘N)").tone(Tone::Muted).leading(MarkColumn::new(div())),
        )
    };
    v_flex().w_full().p_1().border_b_1().border_color(theme.border).child(first).child(second).into_any_element()
}

/// The Connections panel: the header, the panel's bar, the open rows (if
/// any) and the rest.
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

/// The closed rows every panel lists.
fn closed(ids: [&'static str; 4], cx: &App) -> Vec<AnyElement> {
    vec![
        row(ids[0], EngineMark::Postgres, "reporting", Some(Environment::Production), None, None, cx),
        row(ids[1], EngineMark::Oracle, "ledger", Some(Environment::Staging), None, None, cx),
        row(ids[2], EngineMark::MySql, "analytics", None, None, None, cx),
        row(ids[3], EngineMark::MariaDb, "archive 2024", None, None, None, cx),
    ]
}

fn two_open(cx: &App) -> AnyElement {
    let open = vec![
        row("cc-two-shop", EngineMark::Postgres, "Shop", Some(Environment::Production), Some(SHOP), None, cx),
        row("cc-two-wh", EngineMark::MariaDb, "Warehouse", None, Some(WAREHOUSE), None, cx),
    ];
    let mut all = vec![
        row("cc-two-shop-all", EngineMark::Postgres, "Shop", Some(Environment::Production), Some(LISTED), None, cx),
        row("cc-two-wh-all", EngineMark::MariaDb, "Warehouse", None, Some(LISTED), None, cx),
    ];
    all.extend(closed(["cc-two-r", "cc-two-l", "cc-two-a", "cc-two-h"], cx));
    panel("cc-two", open, "6 tabs", all, cx)
}

fn one_open(cx: &App) -> AnyElement {
    let open = vec![row("cc-one-shop", EngineMark::Postgres, "Shop", Some(Environment::Production), Some(SHOP), None, cx)];
    let mut all = vec![
        row("cc-one-shop-all", EngineMark::Postgres, "Shop", Some(Environment::Production), Some(LISTED), None, cx),
        row("cc-one-wh", EngineMark::MariaDb, "Warehouse", None, None, None, cx),
    ];
    all.extend(closed(["cc-one-r", "cc-one-l", "cc-one-a", "cc-one-h"], cx));
    panel("cc-one", open, "4 tabs", all, cx)
}

/// The ✕ in each of its states, on a row of its own.
fn button_states(cx: &App) -> AnyElement {
    let shop = |id: &'static str, reach: Option<Reach>| row(id, EngineMark::Postgres, "Shop", Some(Environment::Production), Some(SHOP), reach, cx);
    let ended = Open { tabs: Some("4 tabs"), live: false, current: false };
    v_flex()
        .w_full()
        .gap_px()
        .child(Caption::new("cc-st-rest-c", "At rest"))
        .child(shop("cc-st-rest", None))
        .child(Caption::new("cc-st-over-c", "Under the pointer: “Close Shop”"))
        .child(shop("cc-st-over", Some(Reach::Pointer)))
        .child(Caption::new("cc-st-keys-c", "With the keyboard"))
        .child(shop("cc-st-keys", Some(Reach::Keyboard)))
        .child(Caption::new("cc-st-end-c", "Session ended, still open"))
        .child(row("cc-st-end", EngineMark::Postgres, "Shop", Some(Environment::Production), Some(ended), None, cx))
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

/// A connected row of the switcher.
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
        .trailing(close(id, name, reach))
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
            item("cc-sw-edit", "Edit Shop…"),
            item("cc-sw-term", "New terminal here"),
            item("cc-sw-re", "Reconnect"),
            item("cc-sw-end", "End session, keep tabs"),
            item("cc-sw-dup", "Duplicate connection…"),
            line(),
            item("cc-sw-close", "Close connection…"),
        ],
        cx,
    )
}

/// The panel row's right-click menu on an open connection. `ids` are its own;
/// `live`: its session is still up, so it can be ended.
fn row_menu(id: &'static str, ids: [&'static str; 11], live: bool, cx: &App) -> AnyElement {
    let [switch, query, term, edit, rename, dup, group, check, copy, end, close] = ids;
    let mut rows = vec![
        item(switch, "Switch to its tab"),
        item(query, "New query tab in it"),
        item(term, "New terminal in it"),
        line(),
        item(edit, "Edit connection…"),
        item(rename, "Rename"),
        item(dup, "Duplicate…"),
        MenuRow::new(group, "Move to group").hint("▸").into_any_element(),
        item(check, "Check again"),
        item(copy, "Copy connection string"),
        line(),
    ];
    if live {
        rows.push(item(end, "End session, keep tabs"));
    }
    rows.push(MenuRow::new(close, "Close connection…").highlighted(live).into_any_element());
    rows.push(MenuRow::new(SharedString::from(format!("{id}-delete")), "Delete…").danger().into_any_element());
    menu(id, rows, cx)
}

/// The question, in the dialog's parts.
fn question(cx: &App) -> AnyElement {
    let theme = cx.theme();
    v_flex()
        .id("cc-question")
        .w(rems(29.3333))
        .p_4()
        .gap_3()
        .bg(theme.popover)
        .border_1()
        .border_color(theme.border)
        .rounded(theme.radius_lg)
        .child(div().text_color(theme.popover_foreground).child(DialogWords::new("cc-q-title", "Close Shop?")))
        .child(
            v_flex()
                .gap_1()
                .text_sm()
                .text_color(theme.muted_foreground)
                .child(DialogWords::new("cc-q-txn", "\u{25CB} A query session has an open transaction: it rolls back."))
                .child(DialogWords::new("cc-q-edits", "2 changes in orders haven\u{2019}t run: they are discarded."))
                .child(DialogWords::new("cc-q-running", "Query 2 is running: it stops."))
                .child(DialogWords::new("cc-q-disk", "\u{2022} report.sql changed on disk: your edits in its tab are lost."))
                .child(DialogWords::new("cc-q-agent", "Claude Code loses the connection.")),
        )
        .child(
            h_flex()
                .w_full()
                .gap_2()
                .child(Button::new("cc-q-cancel").outline().label("Cancel"))
                .child(div().flex_1())
                .child(Button::new("cc-q-review").outline().label("Review tabs"))
                .child(Button::new("cc-q-go").danger().label("Close connection")),
        )
        .into_any_element()
}

/// The status bar with a note where a save's outcome shows.
fn status(id: &'static str, note: &'static str, cx: &App) -> AnyElement {
    let theme = cx.theme();
    div()
        .id(id)
        .w_full()
        .border_1()
        .border_color(theme.border)
        .child(BottomLine::new().count(Some(note.into())))
        .into_any_element()
}

fn nothing_at_stake(cx: &App) -> AnyElement {
    v_flex()
        .w_full()
        .gap_1()
        .child(Caption::new("cc-ns-c", "Closes at once; the status bar says"))
        .child(status("cc-ns", "Closed Shop. Its tabs come back when you open it.", cx))
        .child(Caption::new("cc-ns-off-c", "With “Reopen a connection’s tabs” off"))
        .child(status("cc-ns-off", "Closed Shop.", cx))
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
    let mut rows = vec![
        row("cc-none-shop", EngineMark::Postgres, "Shop", Some(Environment::Production), None, None, cx),
        row("cc-none-wh", EngineMark::MariaDb, "Warehouse", None, None, None, cx),
    ];
    rows.extend(closed(["cc-none-r", "cc-none-l", "cc-none-a", "cc-none-h"], cx));
    let saved = |id: &'static str, mark: EngineMark, name: &'static str, at: &'static str| {
        ListRow::new(id, name).leading(MarkColumn::new(engine_icon(mark, cx).small())).meta([at]).into_any_element()
    };
    let main = v_flex()
        .flex_1()
        .min_w_0()
        .child(div().w_full().px_2().py_1().border_b_1().border_color(theme.border).child(IconButton::in_bar_end("cc-new-tab", AppIcon::Add, "Pick a connection")))
        .child(
            v_flex().w_full().items_center().pt_8().child(
                v_flex()
                    .w(rems(34.))
                    .gap_2()
                    .child(div().w_full().px_2().py_1().border_1().border_color(theme.border).rounded(theme.radius).child(Caption::new("cc-start-find", "Find a connection…")))
                    .child(
                        v_flex()
                            .w_full()
                            .p_1()
                            .border_1()
                            .border_color(theme.border)
                            .rounded(theme.radius_lg)
                            .child(saved("cc-start-shop", EngineMark::Postgres, "Shop", "db.shop:5432/shop"))
                            .child(saved("cc-start-wh", EngineMark::MariaDb, "Warehouse", "db.shop:3306/warehouse"))
                            .child(saved("cc-start-rep", EngineMark::Postgres, "reporting", "reports.shop:5432/reporting"))
                            .child(saved("cc-start-led", EngineMark::Oracle, "ledger", "ledger.shop:1521/FREEPDB1")),
                    ),
            ),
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
        .child(status("cc-none-status", "No connection · Closed Shop. Its tabs come back when you open it.", cx))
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
